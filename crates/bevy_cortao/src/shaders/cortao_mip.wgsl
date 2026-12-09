// CORTAO packed-data mip generation.
//
// The reference implementation writes every mip from the full-resolution pass
// with a dithered sample choice. To keep the number of storage texture bindings
// low and portable, this crate writes mip 0 in the prepass and fills the rest of
// the chain here. Each output texel selects a dithered full-resolution sample
// from its corresponding 2^level block.

struct MipParams {
    source_resolution: vec2<u32>,
    level: u32,
    random_seed: u32,
};

@group(0) @binding(0) var source: texture_2d<u32>;
@group(0) @binding(1) var output: texture_storage_2d<r32uint, write>;
@group(0) @binding(2) var<uniform> params: MipParams;

fn hash32(n: u32) -> u32 {
    return n * (n ^ (n >> 15u));
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let level = params.level;
    let block = 1u << level;

    let size = vec2<u32>(
        max(params.source_resolution.x >> level, 1u),
        max(params.source_resolution.y >> level, 1u),
    );

    let coords = invocation.xy;
    if (coords.x >= size.x || coords.y >= size.y) {
        return;
    }

    let base = vec2<u32>(coords.x << level, coords.y << level);
    let h = hash32(
        coords.x * 1973u + coords.y * 9277u + params.random_seed + level * 26699u,
    );
    let offset = vec2<u32>(h & (block - 1u), (h >> 16u) & (block - 1u));

    var source_coords = base + offset;
    source_coords = min(source_coords, params.source_resolution - vec2<u32>(1u));

    let data = textureLoad(source, vec2<i32>(source_coords), 0).r;
    textureStore(output, vec2<i32>(coords), vec4<u32>(data, 0u, 0u, 0u));
}
