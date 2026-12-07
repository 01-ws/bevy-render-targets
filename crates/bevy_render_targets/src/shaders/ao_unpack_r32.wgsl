@group(0) @binding(0) var packed_ao: texture_2d<u32>;
@group(0) @binding(1) var float_ao: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let size = textureDimensions(packed_ao, 0);
    let coords = invocation.xy;
    if (coords.x >= size.x || coords.y >= size.y) {
        return;
    }

    let packed = textureLoad(packed_ao, vec2<i32>(coords), 0).r;
    let ao = unpack4x8snorm(packed).x;
    textureStore(float_ao, vec2<i32>(coords), vec4<f32>(ao, 0.0, 0.0, 0.0));
}
