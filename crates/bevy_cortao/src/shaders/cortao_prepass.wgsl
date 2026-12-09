// CORTAO prepass
//
// WGSL port of the reference CORTAO prepass. It linearizes the hardware depth
// buffer and stores a low-precision sphere-map encoded view-space normal in the
// low bits of a 32-bit word. Sky pixels are stored as 0.

struct PrepassParams {
    view_from_world: mat4x4<f32>,
    packed_resolution: vec2<u32>,
    random_seed: u32,
    mip_count: u32,
    depth_scale: f32,
    depth_offset: f32,
    is_perspective: u32,
    _padding: u32,
};

@group(0) @binding(0) var depth_texture: texture_depth_2d;
@group(0) @binding(1) var normal_texture: texture_2d<f32>;
@group(0) @binding(2) var packed_output: texture_storage_2d<r32uint, write>;
@group(0) @binding(3) var<uniform> params: PrepassParams;

const PACKED_NORMAL_BITS: u32 = 10u;

fn seed(coords: vec2<u32>) -> u32 {
    let q = coords * vec2<u32>(1597334677u, 3812015801u);
    return q.x ^ q.y;
}

fn hash32(n: u32) -> u32 {
    return n * (n ^ (n >> 15u));
}

fn unpack16(x: u32) -> vec2<u32> {
    return vec2<u32>(x & 0xFFFFu, x >> 16u);
}

fn encode_normal(normal: vec3<f32>, dither: vec2<f32>) -> u32 {
    let bits_per_component = PACKED_NORMAL_BITS / 2u;
    let component_mask = (1u << bits_per_component) - 1u;
    let component_max = f32(component_mask >> 1u);

    let encoded = normal.xy * inverseSqrt(normal.z * 2.0 + 2.0);
    let values = vec2<i32>(floor(encoded * component_max + dither));

    return (u32(values.x) & component_mask)
        | ((u32(values.y) & component_mask) << bits_per_component);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let resolution = params.packed_resolution;
    let coords = invocation.xy;
    if (coords.x >= resolution.x || coords.y >= resolution.y) {
        return;
    }

    let pixel = vec2<i32>(coords);
    let depth = textureLoad(depth_texture, pixel, 0);

    var packed_data = 0u;

    // Bevy uses reverse-Z. The cleared background depth is 0.
    if (depth > 0.0) {
        var linear_depth: f32;
        if (params.is_perspective != 0u) {
            linear_depth = 1.0 / (depth * params.depth_scale + params.depth_offset);
        } else {
            linear_depth = depth * params.depth_scale + params.depth_offset;
        }

        // The normal prepass stores the world-space normal encoded as n*0.5+0.5.
        let world_normal = textureLoad(normal_texture, pixel, 0).rgb * 2.0 - 1.0;
        let view_normal = normalize(
            (params.view_from_world * vec4<f32>(world_normal, 0.0)).xyz,
        );

        let s = hash32(seed(coords) + params.random_seed);
        let dither = vec2<f32>(unpack16(s)) * (1.0 / 65535.0);
        let mask = (1u << PACKED_NORMAL_BITS) - 1u;
        let packed_normal = encode_normal(view_normal, dither);

        packed_data = (bitcast<u32>(linear_depth) & ~mask) | (packed_normal & mask);
    }

    textureStore(packed_output, pixel, vec4<u32>(packed_data, 0u, 0u, 0u));
}
