// The path-traced reference into the picture (see `solari_reference.rs`).
//
// `bevy_solari`'s path tracer has drawn its average into `traced`. It goes
// into the picture wherever the depth prepass has a surface; the sky keeps
// the rasterised pixels (Bevy's atmosphere and the cloud dome), which is what
// Solari's real-time picture has there too.

@group(0) @binding(0) var traced: texture_2d<f32>;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var view_output: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn composite(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(traced)) {
        return;
    }
    let pixel = vec2<i32>(id.xy);
    // Reverse Z: the far plane, nothing drawn, is 0.
    if textureLoad(depth, pixel, 0) == 0.0 {
        return;
    }
    textureStore(view_output, pixel, textureLoad(traced, pixel, 0));
}
