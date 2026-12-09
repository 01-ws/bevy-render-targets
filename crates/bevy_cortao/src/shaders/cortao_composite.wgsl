// CORTAO composite / debug visualization
//
// Multiplies the camera color by the filtered occlusion factor. AO is only
// physically correct when applied to indirect light; this composite is a
// convenient approximation for scenes that cannot easily inject AO into their
// ambient lighting. Set `Cortao::display` to `VisualizeOcclusion` to inspect
// the raw AO buffer instead.

struct CompositeParams {
    viewport: vec4<f32>,
    target_size: vec2<f32>,
    strength: f32,
    mode: u32,
};

struct FullscreenVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var scene_texture: texture_2d<f32>;
@group(0) @binding(1) var ao_texture: texture_2d<u32>;
@group(0) @binding(2) var scene_sampler: sampler;
@group(0) @binding(3) var<uniform> params: CompositeParams;

@fragment
fn fragment(input: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let scene = textureSampleLevel(scene_texture, scene_sampler, input.uv, 0.0);

    let pixel = input.uv * params.target_size;
    let view_uv = (pixel - params.viewport.xy) / params.viewport.zw;

    if (any(view_uv < vec2<f32>(0.0)) || any(view_uv >= vec2<f32>(1.0))) {
        return scene;
    }

    let ao_dimensions = vec2<f32>(textureDimensions(ao_texture, 0));
    let ao_coord = clamp(
        vec2<i32>(view_uv * ao_dimensions),
        vec2<i32>(0),
        vec2<i32>(ao_dimensions) - vec2<i32>(1),
    );
    let packed = unpack4x8snorm(textureLoad(ao_texture, ao_coord, 0).r);

    if (params.mode == 1u) {
        return vec4<f32>(vec3<f32>(packed.x), 1.0);
    }

    if (params.mode == 2u) {
        return vec4<f32>(packed.yzw * 0.5 + 0.5, 1.0);
    }

    if (params.mode == 3u) {
        return scene;
    }

    let factor = mix(1.0, packed.x, params.strength);
    return vec4<f32>(scene.rgb * factor, scene.a);
}
