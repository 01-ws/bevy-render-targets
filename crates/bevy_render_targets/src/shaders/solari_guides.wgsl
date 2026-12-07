// Guide buffers for a denoiser of Solari's lighting: what the surface behind
// every pixel is, read from Bevy's deferred G-buffer.
//
// This is the part of `bevy_solari`'s `resolve_dlss_rr_textures.wesl` (MIT OR
// Apache-2.0) that needs no ray tracing: `bevy_solari` only compiles that
// shader with Bevy's own `dlss` feature, which this crate does not use.

struct Guides {
    world_from_clip: mat4x4<f32>,
    camera_position: vec3<f32>,
    // The resolution the view is rendered at, in pixels.
    size: vec2<f32>,
}

@group(0) @binding(0) var gbuffer: texture_2d<u32>;
@group(0) @binding(1) var depth_buffer: texture_depth_2d;
@group(0) @binding(2) var<uniform> guides: Guides;
@group(0) @binding(3) var diffuse_albedo: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(4) var specular_albedo: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(5) var normal_roughness: texture_storage_2d<rgba16float, write>;
// The roughness by itself, for MetalFX.
@group(0) @binding(6) var roughness_only: texture_storage_2d<r32float, write>;

// `bevy_pbr::deferred::types::unpack_24bit_normal`.
fn unpack_24bit_normal(packed: u32) -> vec2<f32> {
    let unorm1 = packed & 0xFFFu;
    let unorm2 = (packed >> 12u) & 0xFFFu;
    return vec2(f32(unorm1) / 4095.0, f32(unorm2) / 4095.0);
}

// `bevy_render::utils::octahedral_decode`.
fn octahedral_decode(v: vec2<f32>) -> vec3<f32> {
    let f = v * 2.0 - 1.0;
    var n = vec3(f.xy, 1.0 - abs(f.x) - abs(f.y));
    let t = saturate(-n.z);
    let w = select(vec2(t), vec2(-t), n.xy >= vec2(0.0));
    n = vec3(n.xy + w, n.z);
    return normalize(n);
}

// What a surface with this F0 and roughness reflects of a uniform environment
// (Unreal's mobile approximation of the environment BRDF, as Solari uses it).
fn env_brdf_approx2(specular_color: vec3<f32>, alpha: f32, n: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let n_dot_v = abs(dot(n, v));

    var x: vec4<f32>;
    x.x = 1.0;
    x.y = n_dot_v;
    x.z = n_dot_v * n_dot_v;
    x.w = n_dot_v * x.z;

    var y: vec4<f32>;
    y.x = 1.0;
    y.y = alpha;
    y.z = alpha * alpha;
    y.w = alpha * y.z;

    let m1 = mat2x2<f32>(0.99044, 1.29678, -1.28514, -0.755907);
    let m2 = mat3x3<f32>(1.0, 20.3225, 121.563, 2.92338, -27.0302, 626.13, 59.4188, 222.592, 316.627);
    let m3 = mat2x2<f32>(0.0365463, 9.0632, 3.32707, -9.04756);
    let m4 = mat3x3<f32>(1.0, 9.04401, 5.56589, 3.59685, -16.3174, 19.7886, -1.36772, 9.22949, -20.2123);

    var bias = dot(m1 * x.xy, y.xy) / dot(m2 * x.xyw, y.xyw);
    let scale = dot(m3 * x.xy, y.xy) / dot(m4 * x.xzw, y.xyw);

    bias *= saturate(specular_color.g * 50.0);

    return fma(specular_color, vec3(max(0.0, scale)), vec3(max(0.0, bias)));
}

@compute @workgroup_size(8, 8, 1)
fn resolve_guides(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = id.xy;
    if any(pixel >= textureDimensions(normal_roughness)) {
        return;
    }

    let depth = textureLoad(depth_buffer, pixel, 0);
    if depth == 0.0 {
        // The sky: nothing to denoise.
        textureStore(diffuse_albedo, pixel, vec4(0.0));
        textureStore(specular_albedo, pixel, vec4(0.5));
        textureStore(normal_roughness, pixel, vec4(0.0, 0.0, 1.0, 0.0));
        textureStore(roughness_only, pixel, vec4(0.0));
        return;
    }

    // Bevy's packing: base colour and perceptual roughness, emissive,
    // reflectance and metallic, normal and flags.
    let gpixel = textureLoad(gbuffer, pixel, 0);
    let base_rough = unpack4x8unorm(gpixel.r);
    let base_color = pow(base_rough.rgb, vec3(2.2));
    let perceptual_roughness = base_rough.a;
    let roughness = perceptual_roughness * perceptual_roughness;
    let props = unpack4x8unorm(gpixel.b);
    let reflectance = props.r;
    let metallic = props.g;
    let world_normal = octahedral_decode(unpack_24bit_normal(gpixel.a));

    let uv = (vec2<f32>(pixel) + 0.5) / guides.size;
    let ndc = (uv - vec2(0.5)) * vec2(2.0, -2.0);
    let world = guides.world_from_clip * vec4(ndc, depth, 1.0);
    let world_position = world.xyz / world.w;
    let to_camera = normalize(guides.camera_position - world_position);

    let diffuse = base_color * (1.0 - metallic);
    let f0 = mix(vec3(0.16 * reflectance * reflectance), base_color, metallic);
    let specular = env_brdf_approx2(f0, roughness, world_normal, to_camera);

    textureStore(diffuse_albedo, pixel, vec4(diffuse, 0.0));
    textureStore(specular_albedo, pixel, vec4(specular, 0.0));
    textureStore(normal_roughness, pixel, vec4(world_normal, perceptual_roughness));
    textureStore(roughness_only, pixel, vec4(perceptual_roughness));
}
