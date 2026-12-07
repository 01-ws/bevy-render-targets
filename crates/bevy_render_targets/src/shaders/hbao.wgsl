// Horizon-based ambient occlusion (Bavoil, Sainz, Dimitrov, SIGGRAPH 2008).
//
// One shader, four entry points:
//   hbao_ao       - horizon marching into a half/full-res occlusion buffer
//   hbao_blur_x   - depth-aware blur along x
//   hbao_blur_y   - depth-aware blur along y, then the intensity exponent
//   hbao_upsample - depth-aware upsample from half res to the viewport
//
// The only scene input is Bevy's reverse-Z depth prepass: the surface normal
// is rebuilt from depth, as in the paper, so a normal map cannot tilt the
// tangent plane and make a flat wall occlude itself. The output is a
// single-channel float visibility in [0, 1] for the ambient-only PBR bridge.

struct Params {
    inv_projection: mat4x4<f32>,
    full_resolution: vec2<u32>,
    ao_resolution: vec2<u32>,
    // World-space radius of the occlusion.
    radius: f32,
    // Exponent on the visibility; 1 leaves it as computed.
    intensity: f32,
    // Pixels a world unit covers at view distance 1 (at any distance when
    // the projection is orthographic).
    proj_scale: f32,
    // Largest screen radius, in full-resolution pixels.
    max_radius_px: f32,
    // Sine of the elevation the horizon starts at.
    sin_bias: f32,
    // The blur stops at depth steps of about 1 / blur_sharpness world units.
    blur_sharpness: f32,
    directions: u32,
    steps: u32,
    // Full-resolution pixels per occlusion texel: 1 or 2.
    scale: u32,
    is_perspective: u32,
};

@group(0) @binding(0) var depth_tex: texture_depth_2d;
@group(0) @binding(1) var ao_tex: texture_2d<f32>;
@group(0) @binding(2) var output_tex: texture_storage_2d<r16float, write>;
@group(0) @binding(3) var<uniform> params: Params;

const TAU: f32 = 6.283185307179586;

fn in_bounds(coord: vec2<i32>, size: vec2<u32>) -> bool {
    return coord.x >= 0 && coord.y >= 0 && coord.x < i32(size.x) && coord.y < i32(size.y);
}

// Raw reverse-Z depth; 0 is the sky and stands for "nothing here" outside
// the picture as well.
fn load_depth(coord: vec2<i32>) -> f32 {
    if (!in_bounds(coord, params.full_resolution)) {
        return 0.0;
    }
    return textureLoad(depth_tex, coord, 0);
}

// View-space position of a full-resolution pixel. Bevy's NDC is y-up, the
// texture is y-down.
fn view_pos(coord: vec2<i32>, depth: f32) -> vec3<f32> {
    let uv = (vec2<f32>(coord) + vec2<f32>(0.5)) / vec2<f32>(params.full_resolution);
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let view = params.inv_projection * vec4<f32>(ndc, depth, 1.0);
    return view.xyz / view.w;
}

// View-space distance along the view axis, and how fast it changes with the
// raw depth. Only the depth terms of the inverse projection are used, which
// holds for perspective and orthographic projections, off-centre ones
// included.
fn depth_metrics(depth: f32) -> vec2<f32> {
    let m = params.inv_projection;
    let a = m[2].z;
    let b = m[3].z;
    let c = m[2].w;
    let e = m[3].w;
    let w = c * depth + e;
    return vec2<f32>(abs((a * depth + b) / w), abs(a * e - b * c) / (w * w));
}

// Pixels a world unit covers at this view distance.
fn world_to_pixel(view_distance: f32) -> f32 {
    if (params.is_perspective != 0u) {
        return params.proj_scale / max(view_distance, 1e-3);
    }
    return params.proj_scale;
}

// The depth difference a blur or upsample tap may have before it counts as
// another surface: the published sharpness, plus the size of what one tap
// covers, because far away a single tap spans more depth than that.
fn depth_tolerance(view_distance: f32, tap_pixels: f32) -> f32 {
    return 1.0 / params.blur_sharpness + tap_pixels / world_to_pixel(view_distance);
}

// The smaller of the two one-sided differences: at a depth edge it is the one
// that stays on the centre's surface. A neighbour with no geometry is ignored.
fn min_diff_pos(p: vec3<f32>, forward: vec4<f32>, backward: vec4<f32>) -> vec3<f32> {
    let f = forward.xyz - p;
    let b = p - backward.xyz;
    if (forward.w < 0.5) {
        return select(vec3<f32>(0.0), b, backward.w >= 0.5);
    }
    if (backward.w < 0.5) {
        return f;
    }
    return select(b, f, dot(f, f) < dot(b, b));
}

fn min_diff_depth(center: f32, forward: f32, backward: f32) -> f32 {
    let f = forward - center;
    let b = center - backward;
    if (forward <= 0.0) {
        return select(0.0, b, backward > 0.0);
    }
    if (backward <= 0.0) {
        return f;
    }
    return select(b, f, abs(f) < abs(b));
}

fn neighbour_pos(coord: vec2<i32>) -> vec4<f32> {
    let depth = load_depth(coord);
    if (depth <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(view_pos(coord, depth), 1.0);
}

// View-space normal from the depth around a pixel, facing the eye.
fn reconstruct_normal(coord: vec2<i32>, p: vec3<f32>) -> vec3<f32> {
    let dx = min_diff_pos(
        p,
        neighbour_pos(coord + vec2<i32>(1, 0)),
        neighbour_pos(coord - vec2<i32>(1, 0)),
    );
    let dy = min_diff_pos(
        p,
        neighbour_pos(coord + vec2<i32>(0, 1)),
        neighbour_pos(coord - vec2<i32>(0, 1)),
    );
    let to_eye = select(vec3<f32>(0.0, 0.0, 1.0), normalize(-p), params.is_perspective != 0u);
    let n = cross(dx, dy);
    let length_sq = dot(n, n);
    if (length_sq < 1e-20) {
        return to_eye;
    }
    let unit = n * inverseSqrt(length_sq);
    return select(unit, -unit, dot(unit, to_eye) < 0.0);
}

// Per-pixel rotation of the directions and offset of the steps, both in
// [0, 1), repeating every 4x4 texels. Each of the 16 texels has its own value
// of both, evenly spread, so a 4x4 neighbourhood together holds 16 times the
// directions and steps of one pixel, and the blur (whose weights are equal on
// every phase of a period of 4) removes the pattern completely on a surface.
fn interleave(coord: vec2<u32>) -> vec2<f32> {
    var bayer = array<u32, 16>(
        0u, 8u, 2u, 10u,
        12u, 4u, 14u, 6u,
        3u, 11u, 1u, 9u,
        15u, 7u, 13u, 5u,
    );
    let rotation = bayer[(coord.y & 3u) * 4u + (coord.x & 3u)];
    let offset = (rotation * 7u + 3u) & 15u;
    return (vec2<f32>(f32(rotation), f32(offset)) + vec2<f32>(0.5)) / 16.0;
}

@compute @workgroup_size(8, 8, 1)
fn hbao_ao(@builtin(global_invocation_id) invocation: vec3<u32>) {
    if (invocation.x >= params.ao_resolution.x || invocation.y >= params.ao_resolution.y) {
        return;
    }
    let out_coord = vec2<i32>(invocation.xy);
    let coord = vec2<i32>(invocation.xy * params.scale);

    let depth = load_depth(coord);
    if (depth <= 0.0) {
        textureStore(output_tex, out_coord, vec4<f32>(0.0));
        return;
    }
    let p = view_pos(coord, depth);
    let view_distance = depth_metrics(depth).x;

    // The radius in pixels; clamped, the world radius shrinks with it so the
    // falloff still reaches zero at the last step.
    let wanted_px = params.radius * world_to_pixel(view_distance);
    if (wanted_px < 1.0) {
        textureStore(output_tex, out_coord, vec4<f32>(0.0));
        return;
    }
    let radius_px = min(wanted_px, params.max_radius_px);
    let radius = params.radius * radius_px / wanted_px;
    let inv_radius_sq = 1.0 / (radius * radius);

    let n = reconstruct_normal(coord, p);
    let noise = interleave(invocation.xy);
    let step_px = radius_px / f32(params.steps);
    let sector = TAU / f32(params.directions);

    var occlusion = 0.0;
    for (var d: u32 = 0u; d < params.directions; d = d + 1u) {
        let angle = (f32(d) + noise.x) * sector;
        let direction = vec2<f32>(cos(angle), sin(angle));

        // The horizon starts at the bias above the tangent plane, so that
        // nearly coplanar geometry (coarse tessellation, depth precision)
        // does not occlude.
        var horizon = params.sin_bias;
        for (var s: u32 = 0u; s < params.steps; s = s + 1u) {
            // At least a pixel out, or the sample is the centre itself.
            let distance_px = max((f32(s) + noise.y) * step_px, 1.0);
            let sample_coord = coord + vec2<i32>(round(direction * distance_px));
            let sample_depth = load_depth(sample_coord);
            if (sample_depth <= 0.0) {
                continue;
            }

            let v = view_pos(sample_coord, sample_depth) - p;
            let distance_sq = dot(v, v);
            if (distance_sq >= radius * radius) {
                continue;
            }

            // Sine of the sample's elevation above the tangent plane. The
            // paper measures the horizon and the tangent from the view plane
            // and subtracts their sines; measuring from the tangent plane is
            // the form later implementations use.
            let sin_elevation = dot(n, v) * inverseSqrt(max(distance_sq, 1e-12));
            if (sin_elevation > horizon) {
                // A raised horizon adds the newly covered part, weighted by
                // the distance attenuation W(r) = 1 - r^2 of the sample that
                // raised it.
                occlusion += (sin_elevation - horizon) * (1.0 - distance_sq * inv_radius_sq);
                horizon = sin_elevation;
            }
        }
    }

    // A direction fully covered from the bias up counts as 1.
    let normalized = occlusion / (f32(params.directions) * (1.0 - params.sin_bias));
    textureStore(output_tex, out_coord, vec4<f32>(clamp(normalized, 0.0, 1.0), 0.0, 0.0, 0.0));
}

// One pass of the separable blur over the occlusion (not yet the visibility).
// A tap is weighted by how far its depth is from the centre's surface, which
// is taken as a plane through the centre with the slope of its neighbours:
// raw depth is linear across the screen on a plane, so a floor seen at a
// shallow angle is still blurred, and a step in depth is not.
fn blur(coord: vec2<i32>, axis: vec2<i32>) -> f32 {
    let scale = i32(params.scale);
    let center_depth = load_depth(coord * scale);
    if (center_depth <= 0.0) {
        return 0.0;
    }
    let metrics = depth_metrics(center_depth);
    let tolerance = depth_tolerance(metrics.x, f32(params.scale));
    let slope = min_diff_depth(
        center_depth,
        load_depth((coord + axis) * scale),
        load_depth((coord - axis) * scale),
    );

    var sum = 0.0;
    var weight_sum = 0.0;
    for (var r: i32 = -3; r <= 3; r = r + 1) {
        let tap = coord + axis * r;
        if (!in_bounds(tap, params.ao_resolution)) {
            continue;
        }
        let tap_depth = load_depth(tap * scale);
        if (tap_depth <= 0.0) {
            continue;
        }
        let off_plane = (tap_depth - (center_depth + f32(r) * slope)) * metrics.y / tolerance;
        // 1 2 3 4 3 2 1: every phase of a 4-texel period gets the same total.
        let weight = f32(4 - abs(r)) * exp(-off_plane * off_plane);
        sum += textureLoad(ao_tex, tap, 0).r * weight;
        weight_sum += weight;
    }
    return sum / max(weight_sum, 1e-6);
}

@compute @workgroup_size(8, 8, 1)
fn hbao_blur_x(@builtin(global_invocation_id) invocation: vec3<u32>) {
    if (invocation.x >= params.ao_resolution.x || invocation.y >= params.ao_resolution.y) {
        return;
    }
    let coord = vec2<i32>(invocation.xy);
    let occlusion = blur(coord, vec2<i32>(1, 0));
    textureStore(output_tex, coord, vec4<f32>(occlusion, 0.0, 0.0, 0.0));
}

@compute @workgroup_size(8, 8, 1)
fn hbao_blur_y(@builtin(global_invocation_id) invocation: vec3<u32>) {
    if (invocation.x >= params.ao_resolution.x || invocation.y >= params.ao_resolution.y) {
        return;
    }
    let coord = vec2<i32>(invocation.xy);
    let occlusion = blur(coord, vec2<i32>(0, 1));
    // The exponent comes after the blur: applied to the noisy samples it
    // would brighten their average.
    // The floor keeps pow defined when the intensity is 0.
    let visibility = pow(clamp(1.0 - occlusion, 1e-4, 1.0), params.intensity);
    textureStore(output_tex, coord, vec4<f32>(visibility, 0.0, 0.0, 0.0));
}

@compute @workgroup_size(8, 8, 1)
fn hbao_upsample(@builtin(global_invocation_id) invocation: vec3<u32>) {
    if (invocation.x >= params.full_resolution.x || invocation.y >= params.full_resolution.y) {
        return;
    }
    let coord = vec2<i32>(invocation.xy);
    let center_depth = load_depth(coord);
    if (center_depth <= 0.0) {
        textureStore(output_tex, coord, vec4<f32>(1.0, 0.0, 0.0, 0.0));
        return;
    }
    let metrics = depth_metrics(center_depth);
    let tolerance = depth_tolerance(metrics.x, 1.0);
    let slope = vec2<f32>(
        min_diff_depth(
            center_depth,
            load_depth(coord + vec2<i32>(1, 0)),
            load_depth(coord - vec2<i32>(1, 0)),
        ),
        min_diff_depth(
            center_depth,
            load_depth(coord + vec2<i32>(0, 1)),
            load_depth(coord - vec2<i32>(0, 1)),
        ),
    );

    // Occlusion texel i was computed at full-resolution pixel 2i: an even
    // pixel has its own texel, an odd one lies halfway between two.
    let base = coord / 2;
    let fraction = vec2<f32>(coord - base * 2) * 0.5;
    let last = vec2<i32>(params.ao_resolution) - vec2<i32>(1);

    var sum = 0.0;
    var weight_sum = 0.0;
    for (var i: i32 = 0; i < 4; i = i + 1) {
        let corner = vec2<i32>(i & 1, i >> 1);
        let texel = min(base + corner, last);
        let source = texel * 2;
        let source_depth = load_depth(source);
        if (source_depth <= 0.0) {
            continue;
        }
        let bilinear = mix(vec2<f32>(1.0) - fraction, fraction, vec2<f32>(corner));
        let expected = center_depth + dot(vec2<f32>(source - coord), slope);
        let off_plane = (source_depth - expected) * metrics.y / tolerance;
        // The small constant keeps a texel on the pixel's own surface usable
        // when the bilinear weight of its corner is zero.
        let weight = (bilinear.x * bilinear.y + 0.01) * exp(-off_plane * off_plane);
        sum += textureLoad(ao_tex, texel, 0).r * weight;
        weight_sum += weight;
    }

    // No texel on this surface (a detail thinner than two pixels): take the
    // nearest one as it is.
    var visibility = textureLoad(ao_tex, min(base, last), 0).r;
    if (weight_sum > 1e-6) {
        visibility = sum / weight_sum;
    }
    textureStore(output_tex, coord, vec4<f32>(clamp(visibility, 0.0, 1.0), 0.0, 0.0, 0.0));
}
