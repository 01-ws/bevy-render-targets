// CORTAO main pass
//
// WGSL port of the reference CORTAO main pass. The algorithm builds a screen
// space proxy of circular occluders around each pixel, then traces a fixed set
// of golden-angle rays against them. Ray states are accumulated in a 16-bit
// mask. A precomputed occluder table replaces per-ray occluder tests, and a
// precomputed bent-normal table replaces the per-ray bent-normal sum.

struct MainParams {
    unproject_params: vec4<f32>,
    projection_params: vec4<f32>,
    view_from_world: mat4x4<f32>,
    packed_resolution: vec2<u32>,
    random_seed: u32,
    normal_bias: f32,
    radius: f32,
    max_apparent_circle_radius_coefficient: f32,
    mip_bias: f32,
    inverse_max_slope_compensation: f32,
    backface_threshold: f32,
    backface_boost: f32,
    mip_count: u32,
    is_perspective: u32,
    // Packed-buffer pixels per output pixel, along each axis: 1, or 2 when the
    // occlusion is traced for one pixel in four.
    output_scale: u32,
};

@group(0) @binding(0) var packed_mips: texture_2d<u32>;
@group(0) @binding(1) var normal_texture: texture_2d<f32>;
@group(0) @binding(2) var occluder_lut: texture_3d<u32>;
@group(0) @binding(3) var<storage, read> bent_normal_lut: array<u32>;
@group(0) @binding(4) var<uniform> params: MainParams;
@group(0) @binding(5) var result_output: texture_storage_2d<r32uint, write>;

const PI2: f32 = 6.283185307179586;
const GOLDEN_ANGLE: f32 = 2.399963229728653;
const SAMPLE_COUNT: u32 = 16u;
const RAY_COUNT: u32 = 16u;
const PACKED_NORMAL_BITS: u32 = 10u;

// The sampling spiral, worked out once. For sample `i` of `SAMPLE_COUNT`, with
// `angle = i * GOLDEN_ANGLE`, `inner = (i / n)^1.75` and
// `outer = ((i + 1) / n)^1.75` (the exponent is half the skew, 3.5):
// the spiral point at the inner radius (xy) and at the outer one (zw).
const SPIRAL: array<vec4<f32>, 16> = array<vec4<f32>, 16>(
    vec4<f32>(0.0, 0.0, 0.0078125, 0.0),
    vec4<f32>(-0.00576069436, 0.00527726792, -0.0193765889, 0.0177505427),
    vec4<f32>(0.00229737433, -0.0261773955, 0.0046708021, -0.0532213809),
    vec4<f32>(0.0325064221, 0.0423988714, 0.0537789056, 0.0701450591),
    vec4<f32>(-0.0870371979, -0.0153956548, -0.128616718, -0.0227504864),
    vec4<f32>(0.110205698, -0.0701038441, 0.151625145, -0.096451506),
    vec4<f32>(-0.046651607, 0.173541653, -0.0610975071, 0.227279681),
    vec4<f32>(-0.108473818, -0.208859736, -0.137028478, -0.263839997),
    vec4<f32>(0.279261892, 0.101985995, 0.343185232, 0.125330696),
    vec4<f32>(-0.337713778, 0.139403338, -0.406091957, 0.167628857),
    vec4<f32>(0.186207905, -0.397915477, 0.220006399, -0.470140896),
    vec4<f32>(0.155349741, 0.495279453, 0.180900811, 0.576740291),
    vec4<f32>(-0.522973097, -0.3030736, -0.601607213, -0.348643677),
    vec4<f32>(0.679111855, -0.149300836, 0.773151331, -0.169975151),
    vec4<f32>(-0.455281165, 0.647590607, -0.513706812, 0.730695078),
    vec4<f32>(-0.114786018, -0.885795775, -0.12851069, -0.991708124),
);

// Per sample: its weight `sqrt(outer^2 - inner^2)` (x) and its mip offset
// `log2(outer)` (y).
const SAMPLE_SHAPE: array<vec2<f32>, 16> = array<vec2<f32>, 16>(
    vec2<f32>(0.0078125, -7.0),
    vec2<f32>(0.0250898149, -5.25),
    vec2<f32>(0.0465166401, -4.22631562),
    vec2<f32>(0.0704142615, -3.5),
    vec2<f32>(0.0961631156, -2.93662583),
    vec2<f32>(0.123422984, -2.47631562),
    vec2<f32>(0.151973291, -2.08712889),
    vec2<f32>(0.181657339, -1.75),
    vec2<f32>(0.212357103, -1.45263125),
    vec2<f32>(0.243979967, -1.18662583),
    vec2<f32>(0.276451021, -0.945994667),
    vec2<f32>(0.309708232, -0.726315624),
    vec2<f32>(0.343699265, -0.524230493),
    vec2<f32>(0.378379282, -0.337128886),
    vec2<f32>(0.413709381, -0.162941458),
    vec2<f32>(0.44965544, 0.0),
);

fn seed2(coords: vec2<u32>) -> u32 {
    let q = coords * vec2<u32>(1597334677u, 3812015801u);
    return q.x ^ q.y;
}

fn hash32(n: u32) -> u32 {
    return n * (n ^ (n >> 15u));
}

fn hash2(n: vec2<u32>) -> vec2<u32> {
    return n * (n ^ (n >> vec2<u32>(15u, 15u)));
}

fn unpack16(x: u32) -> vec2<u32> {
    return vec2<u32>(x & 0xFFFFu, x >> 16u);
}

fn unpack_depth(packed: u32) -> f32 {
    return bitcast<f32>(packed);
}

fn decode_normal(packed: u32) -> vec3<f32> {
    let bits_per_component = PACKED_NORMAL_BITS / 2u;
    let component_mask = (1u << bits_per_component) - 1u;
    let component_max = f32(component_mask >> 1u);

    let shift_x = 32u - bits_per_component;
    let shift_y = 32u - bits_per_component * 2u;

    let x = i32(packed << shift_x) >> shift_x;
    let y = i32(packed << shift_y) >> shift_x;

    let encoded = vec2<f32>(f32(x), f32(y)) / component_max;
    let z = 1.0 - encoded.x * encoded.x - encoded.y * encoded.y;

    return vec3<f32>(encoded * (2.0 * sqrt(z)), z * 2.0 - 1.0);
}

fn packed_size(level: u32) -> vec2<u32> {
    return vec2<u32>(
        max(params.packed_resolution.x >> level, 1u),
        max(params.packed_resolution.y >> level, 1u),
    );
}

// Nearest-neighbor sample with the reference implementation's clamp-to-border
// behavior. Sampling outside the viewport returns zero, which is the packed
// representation of the sky.
fn sample_packed(tex_coords: vec2<f32>, lod: f32) -> u32 {
    if (any(tex_coords < vec2<f32>(0.0)) || any(tex_coords >= vec2<f32>(1.0))) {
        return 0u;
    }

    var level = i32(round(lod));
    level = clamp(level, 0, i32(params.mip_count) - 1);

    let size = packed_size(u32(level));
    let max_coord = vec2<i32>(size) - vec2<i32>(1);
    let coord = clamp(
        vec2<i32>(floor(tex_coords * vec2<f32>(size))),
        vec2<i32>(0),
        max_coord,
    );

    return textureLoad(packed_mips, coord, level).r;
}

fn sample_occluder_lut(tex_coords: vec3<f32>) -> u32 {
    let dimensions = vec3<f32>(textureDimensions(occluder_lut, 0));
    let coord = vec3<i32>(clamp(
        floor(tex_coords * dimensions),
        vec3<f32>(0.0),
        dimensions - vec3<f32>(1.0),
    ));
    return textureLoad(occluder_lut, coord, 0).r;
}

fn load_bent_normal(ray_bits: u32) -> vec3<f32> {
    let packed = bent_normal_lut[ray_bits];
    let x = clamp(f32(i32(packed << 24u) >> 24u) / 127.0, -1.0, 1.0);
    let y = clamp(f32(i32(packed << 16u) >> 24u) / 127.0, -1.0, 1.0);
    let z = sqrt(max(0.0, 1.0 - x * x - y * y));
    return vec3<f32>(x, y, z);
}

fn unproject_with_offset(
    unproject_params: vec4<f32>,
    tex_coords: vec2<f32>,
    linear_depth: f32,
    offset: vec3<f32>,
) -> vec3<f32> {
    let direction = tex_coords * unproject_params.xy + unproject_params.zw;

    if (params.is_perspective != 0u) {
        return vec3<f32>(direction, -1.0) * linear_depth + offset;
    }

    return vec3<f32>(direction, -linear_depth) + offset;
}

struct Basis {
    tangent: vec3<f32>,
    bitangent: vec3<f32>,
};

// Frisvad's arbitrary orthonormal tangent basis construction.
fn construct_basis(normal: vec3<f32>) -> Basis {
    let a = 1.0 / max(1.0 + normal.z, 1e-5);
    let b = normal.x * normal.y * a;
    return Basis(
        vec3<f32>(normal.x * normal.x * a - 1.0, b, normal.x),
        vec3<f32>(b, normal.y * normal.y * a - 1.0, normal.y),
    );
}

// A surface that is seen faces the viewer. A shading normal that does not
// (normal maps and interpolated normals at grazing angles, cards drawn from
// both sides) puts the whole neighbourhood above its tangent plane, and the
// pixel comes out black. Such a normal is mirrored to the viewer's side; at
// zero the result is the normal itself, so nothing jumps.
fn toward_viewer(normal: vec3<f32>, view_direction: vec3<f32>) -> vec3<f32> {
    let facing = dot(normal, view_direction);
    if (facing >= 0.0) {
        return normal;
    }
    return normalize(normal - 2.0 * facing * view_direction);
}

fn ray_direction(index: u32) -> vec3<f32> {
    let angle = f32(index) * GOLDEN_ANGLE;
    let radius = sqrt((f32(index) + 0.5) / f32(RAY_COUNT));
    return vec3<f32>(
        cos(angle) * radius,
        sin(angle) * radius,
        sqrt(1.0 - radius * radius),
    );
}

fn compute_ray_occlusion(
    offset_dither: f32,
    offset_transform: mat3x3<f32>,
    tangent: vec3<f32>,
    bitangent: vec3<f32>,
    normal: vec3<f32>,
    base_mip_bias: f32,
    view_position: vec3<f32>,
    view_direction: vec3<f32>,
    max_radius: f32,
) -> u32 {
    var ray_bits = 0u;

    for (var i: u32 = 0u; i < SAMPLE_COUNT; i = i + 1u) {
        let spiral = SPIRAL[i];
        let sample_weight = SAMPLE_SHAPE[i].x;
        let sample_mipmap = SAMPLE_SHAPE[i].y;

        let sample_offset = mix(spiral.xy, spiral.zw, offset_dither);

        let projected = offset_transform * vec3<f32>(sample_offset, 1.0);
        var sample_coords = projected.xy;
        sample_coords /= projected.z;

        let mipmap = base_mip_bias + sample_mipmap;
        let packed = sample_packed(sample_coords, mipmap);
        let sample_depth = unpack_depth(packed);

        let delta_position = unproject_with_offset(
            params.unproject_params,
            sample_coords,
            sample_depth,
            -view_position,
        );

        let length_squared = dot(delta_position, delta_position);
        if (
            length_squared < max_radius * max_radius
            && dot(delta_position, normal) > 0.0
        ) {
            let inverse_length = inverseSqrt(length_squared);
            var direction = delta_position * inverse_length;

            let sample_normal = toward_viewer(decode_normal(packed), view_direction);

            let slope_compensation = inverseSqrt(max(
                dot(sample_normal, view_direction),
                params.inverse_max_slope_compensation,
            ));
            var occluder_radius = (max_radius * sample_weight)
                * (slope_compensation * inverse_length);

            let sample_dot = dot(sample_normal, direction);
            if (sample_dot < params.backface_threshold) {
                // Not a backface occluder. Move the occluder one radius into
                // the surface to avoid self-occlusion.
                let adjusted_offset = -occluder_radius
                    / max(1.0 - occluder_radius * occluder_radius * 0.5, 0.000001);
                direction = normalize(
                    direction + sample_normal * adjusted_offset,
                );
            } else {
                // Backface occluder: optionally boost slope compensation to
                // reduce light leaking through thin surfaces.
                occluder_radius *= mix(1.0, slope_compensation, params.backface_boost);
            }

            // Transform the occluder direction into the ray-tracing tangent
            // space. The basis is orthonormal, so this is just a projection.
            let hemisphere_direction = vec3<f32>(
                dot(direction, tangent),
                dot(direction, bitangent),
                dot(direction, normal),
            );

            // Sphere-map the tangent-space direction and use it, together with
            // the normalized occluder radius, as 3D lookup coordinates.
            let mul = inverseSqrt(max(hemisphere_direction.z * 8.0 + 8.0, 1e-6));
            let sphere_map = hemisphere_direction.xy * mul + vec2<f32>(0.5);
            let lookup = vec3<f32>(sphere_map, occluder_radius * sqrt(0.5));

            var occluder_bits = sample_occluder_lut(lookup);

            // The sphere-map projection degenerates when the tangent-space
            // direction is (0, 0, -1); ignore the invalid lookup in that case.
            if (hemisphere_direction.z <= -0.99) {
                occluder_bits = 0u;
            }

            ray_bits |= occluder_bits;
        }
    }

    return ray_bits;
}

fn resolve_occlusion(ray_bits: u32) -> f32 {
    return 1.0 - f32(countOneBits(ray_bits)) / f32(RAY_COUNT);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let resolution = params.packed_resolution;
    // The pixel of the packed buffer this output pixel stands for: itself, or
    // the first of its 2x2 block. The filter pass knows which.
    let coords = invocation.xy * params.output_scale;
    if (coords.x >= resolution.x || coords.y >= resolution.y) {
        return;
    }

    let pixel = vec2<i32>(invocation.xy);
    let source_pixel = vec2<i32>(coords);
    let tex_coords = (vec2<f32>(coords) + 0.5) / vec2<f32>(resolution);

    let linear_depth = unpack_depth(sample_packed(tex_coords, 0.0));
    if (linear_depth == 0.0) {
        // Sky: store unoccluded so the composite does not darken the background.
        textureStore(
            result_output,
            pixel,
            vec4<u32>(pack4x8snorm(vec4<f32>(1.0, 0.0, 0.0, 1.0)), 0u, 0u, 0u),
        );
        return;
    }

    let world_normal = textureLoad(normal_texture, source_pixel, 0).rgb * 2.0 - 1.0;
    var normal = normalize(
        (params.view_from_world * vec4<f32>(world_normal, 0.0)).xyz,
    );

    var view_position = unproject_with_offset(
        params.unproject_params,
        tex_coords,
        linear_depth,
        vec3<f32>(0.0),
    );

    let random = hash2(
        vec2<u32>(seed2(coords)) + unpack16(params.random_seed),
    );

    let random_sample_rotation = f32(random.x) * (PI2 / 4294967295.0);
    let offset_dither = f32(random.y) * (1.0 / 4294967295.0);
    let random_tangent_rotation = f32(
        random.x ^ random.y ^ params.random_seed,
    ) * (PI2 / 4294967295.0);

    let sample_rotation = vec2<f32>(
        sin(random_sample_rotation),
        cos(random_sample_rotation),
    );

    var clamped_radius: f32;
    var base_mip_bias: f32;
    var offset_transform: mat3x3<f32>;
    var view_direction = vec3<f32>(0.0, 0.0, 1.0);

    if (params.is_perspective != 0u) {
        // Enforce the maximum screen-space radius, expressed as a linear
        // function of depth.
        clamped_radius = min(
            params.radius,
            linear_depth * params.max_apparent_circle_radius_coefficient,
        );

        // Near the sampling sphere, the visible circle is larger than the
        // sphere's cross-section. Expand it enough to cover the whole sphere.
        let inverse_circle_distance = inverseSqrt(max(
            linear_depth * linear_depth - clamped_radius * clamped_radius,
            1e-8,
        ));
        let apparent_circle_radius = clamped_radius * inverse_circle_distance;
        let circle_radius = apparent_circle_radius * linear_depth;

        view_direction = -normalize(view_position);

        // The sample pattern is stretched near the screen edges. Compensate in
        // the mip bias to keep cache coherency.
        let stretch_multiplier = inverseSqrt(max(view_direction.z, 1e-6));
        base_mip_bias = log2(apparent_circle_radius * stretch_multiplier)
            + params.mip_bias;

        normal = toward_viewer(normal, view_direction);
        let pixel_size = params.normal_bias * linear_depth;
        view_position += normal * pixel_size;

        let scaled_rotation = sample_rotation * circle_radius;
        let rotation_scale_matrix = mat3x3<f32>(
            vec3<f32>(scaled_rotation.x, scaled_rotation.y, 0.0),
            vec3<f32>(-scaled_rotation.y, scaled_rotation.x, 0.0),
            vec3<f32>(0.0, 0.0, 1.0),
        );

        let sampling_basis = construct_basis(view_direction);
        var right = sampling_basis.tangent;
        let up = sampling_basis.bitangent;

        // Randomly flip the spiral direction. This cancels some sampling error.
        if ((random.x & 1u) == 0u) {
            right = -right;
        }

        let circle_matrix = mat3x3<f32>(right, up, view_position);
        let projection_matrix = mat3x3<f32>(
            vec3<f32>(params.projection_params.x, 0.0, 0.0),
            vec3<f32>(0.0, params.projection_params.y, 0.0),
            vec3<f32>(
                params.projection_params.z,
                params.projection_params.w,
                -1.0,
            ),
        );

        offset_transform = projection_matrix * (circle_matrix * rotation_scale_matrix);
    } else {
        clamped_radius = params.radius;
        base_mip_bias = params.mip_bias;

        normal = toward_viewer(normal, view_direction);
        let pixel_size = params.normal_bias;
        view_position += normal * pixel_size;

        let rotation_scale_matrix = mat3x3<f32>(
            vec3<f32>(sample_rotation.x, sample_rotation.y, 0.0),
            vec3<f32>(-sample_rotation.y, sample_rotation.x, 0.0),
            vec3<f32>(0.0, 0.0, 1.0),
        );

        let projection_matrix = mat3x3<f32>(
            vec3<f32>(clamped_radius * params.projection_params.x, 0.0, 0.0),
            vec3<f32>(0.0, clamped_radius * params.projection_params.y, 0.0),
            vec3<f32>(tex_coords, 1.0),
        );

        offset_transform = projection_matrix * rotation_scale_matrix;
    }

    let tangent_basis = construct_basis(normal);
    let s = sin(random_tangent_rotation);
    let c = cos(random_tangent_rotation);
    let tangent = c * tangent_basis.tangent + s * tangent_basis.bitangent;
    let bitangent = c * tangent_basis.bitangent - s * tangent_basis.tangent;

    let ray_bits = compute_ray_occlusion(
        offset_dither,
        offset_transform,
        tangent,
        bitangent,
        normal,
        base_mip_bias,
        view_position,
        view_direction,
        clamped_radius,
    );

    let occlusion = resolve_occlusion(ray_bits);
    let bent_normal_tangent = load_bent_normal(ray_bits);
    let bent_normal = tangent * bent_normal_tangent.x
        + bitangent * bent_normal_tangent.y
        + normal * bent_normal_tangent.z;

    textureStore(
        result_output,
        pixel,
        vec4<u32>(
            pack4x8snorm(vec4<f32>(
                occlusion,
                bent_normal.x,
                bent_normal.y,
                bent_normal.z,
            )),
            0u,
            0u,
            0u,
        ),
    );
}
