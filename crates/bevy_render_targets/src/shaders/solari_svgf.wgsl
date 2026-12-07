// A denoiser for Solari's lighting that needs no vendor SDK: temporal
// accumulation, then an edge-avoiding a-trous wavelet filter steered by the
// variance of each pixel (Schied et al., "Spatiotemporal Variance-Guided
// Filtering", HPG 2017; Dammertz et al., "Edge-Avoiding A-Trous Wavelet
// Transform", HPG 2010). Written for this crate; plain WGSL.
//
// Solari writes one lit colour per pixel. The surface colour is divided out
// before filtering and multiplied back in afterwards, so textures stay sharp
// and only the light is blurred. Diffuse and specular light are not told
// apart: a mirror keeps its noise for longer and its reflection smears while
// it moves.
//
// Each pipeline has its own layout, made from the bindings its entry point
// uses.

struct Denoise {
    world_from_clip: mat4x4<f32>,
    camera_position: vec3<f32>,
    exposure: f32,
    // The resolution the view is rendered at, in pixels.
    size: vec2<f32>,
    // Above 0.5: what the last frames saw is no use (first frame, new size).
    reset: f32,
}

@group(0) @binding(0) var<uniform> denoise: Denoise;
@group(0) @binding(1) var gbuffer: texture_2d<u32>;
@group(0) @binding(2) var depth_buffer: texture_depth_2d;
@group(0) @binding(3) var motion_vectors: texture_2d<f32>;
// Solari's picture, as it left it in the view target.
@group(0) @binding(4) var noisy: texture_2d<f32>;
// Last frame: normal (octahedral), distance to the camera, frames gathered.
@group(0) @binding(5) var previous_surface: texture_2d<f32>;
// Last frame: light gathered so far, and the mean of its squared luminance.
@group(0) @binding(6) var previous_light: texture_2d<f32>;
@group(0) @binding(7) var surface_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var light_out: texture_storage_2d<rgba16float, write>;
// Light and its variance, between the filter's passes.
@group(0) @binding(9) var filter_in: texture_2d<f32>;
@group(0) @binding(10) var surface: texture_2d<f32>;
// The next pass's input, or the view target for the last one.
@group(0) @binding(11) var filter_out: texture_storage_2d<rgba16float, write>;

// Frames a pixel gathers at most: more is smoother and slower to follow a
// light that changes.
const MAX_HISTORY: f32 = 32.0;
// Light brighter than this (after exposure, per unit of surface colour) is a
// firefly: one lucky ray that would take seconds to average away. Without
// ReSTIR the sun itself arrives as rare bright samples, so this is generous;
// its square still has to fit a 16-bit float.
const MAX_LUMINANCE: f32 = 128.0;
// How far the luminance of a neighbour may be off, in standard deviations.
const SIGMA_LUMINANCE: f32 = 4.0;
const NORMAL_POWER: f32 = 64.0;

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3(0.2126, 0.7152, 0.0722));
}

// `bevy_pbr::deferred::types::unpack_24bit_normal`.
fn unpack_24bit_normal(packed: u32) -> vec2<f32> {
    let unorm1 = packed & 0xFFFu;
    let unorm2 = (packed >> 12u) & 0xFFFu;
    return vec2(f32(unorm1) / 4095.0, f32(unorm2) / 4095.0);
}

// `bevy_render::utils::octahedral_encode` and `octahedral_decode`.
fn octahedral_encode(v: vec3<f32>) -> vec2<f32> {
    let n = v / (abs(v.x) + abs(v.y) + abs(v.z));
    let wrap = (1.0 - abs(n.yx)) * select(vec2(-1.0), vec2(1.0), n.xy > vec2(0.0));
    let n_xy = select(wrap, n.xy, n.z >= 0.0);
    return n_xy * 0.5 + 0.5;
}

fn octahedral_decode(v: vec2<f32>) -> vec3<f32> {
    let f = v * 2.0 - 1.0;
    var n = vec3(f.xy, 1.0 - abs(f.x) - abs(f.y));
    let t = saturate(-n.z);
    let w = select(vec2(t), vec2(-t), n.xy >= vec2(0.0));
    n = vec3(n.xy + w, n.z);
    return normalize(n);
}

// `bevy_pbr::rgb9e5::rgb9e5_to_vec3_`.
fn rgb9e5_to_vec3(v: u32) -> vec3<f32> {
    let exponent = i32(extractBits(v, 27u, 5u)) - 15 - 9;
    let scale = exp2(f32(exponent));
    return vec3(
        f32(extractBits(v, 0u, 9u)),
        f32(extractBits(v, 9u, 9u)),
        f32(extractBits(v, 18u, 9u)),
    ) * scale;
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

// The surface behind a pixel, from Bevy's deferred G-buffer.
struct Surface {
    normal: vec3<f32>,
    // Metres from the camera.
    distance: f32,
    // What the surface makes of white light, diffuse and specular together.
    albedo: vec3<f32>,
    // What it emits, exposed like the picture: light Solari adds without noise.
    emissive: vec3<f32>,
}

fn resolve_surface(pixel: vec2<u32>, depth: f32) -> Surface {
    let gpixel = textureLoad(gbuffer, pixel, 0);
    let base_rough = unpack4x8unorm(gpixel.r);
    let base_color = pow(base_rough.rgb, vec3(2.2));
    let roughness = base_rough.a * base_rough.a;
    let props = unpack4x8unorm(gpixel.b);
    let reflectance = props.r;
    let metallic = props.g;

    let uv = (vec2<f32>(pixel) + 0.5) / denoise.size;
    let ndc = (uv - vec2(0.5)) * vec2(2.0, -2.0);
    let world = denoise.world_from_clip * vec4(ndc, depth, 1.0);
    let to_camera = denoise.camera_position - world.xyz / world.w;

    var out: Surface;
    out.normal = octahedral_decode(unpack_24bit_normal(gpixel.a));
    out.distance = length(to_camera);
    let f0 = mix(vec3(0.16 * reflectance * reflectance), base_color, metallic);
    let specular = env_brdf_approx2(f0, roughness, out.normal, to_camera / out.distance);
    out.albedo = max(base_color * (1.0 - metallic) + specular, vec3(0.03));
    out.emissive = rgb9e5_to_vec3(gpixel.g) * denoise.exposure;
    return out;
}

// Adds this frame's light to what the pixel's surface gathered before.
@compute @workgroup_size(8, 8, 1)
fn temporal(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = id.xy;
    let size = textureDimensions(light_out);
    if any(pixel >= size) {
        return;
    }

    let depth = textureLoad(depth_buffer, pixel, 0);
    if depth == 0.0 {
        // The sky: nothing to denoise, and nothing to gather from later.
        textureStore(surface_out, pixel, vec4(0.0));
        textureStore(light_out, pixel, vec4(0.0));
        textureStore(filter_out, pixel, vec4(0.0));
        return;
    }
    let here = resolve_surface(pixel, depth);

    var light = max(textureLoad(noisy, pixel, 0).rgb - here.emissive, vec3(0.0)) / here.albedo;
    var light_luminance = luminance(light);
    if !(light_luminance < 1.0e9) {
        // Not a number, or no end of it.
        light = vec3(0.0);
        light_luminance = 0.0;
    }
    if light_luminance > MAX_LUMINANCE {
        light *= MAX_LUMINANCE / light_luminance;
        light_luminance = MAX_LUMINANCE;
    }

    // Where this surface was a frame ago, and what the four pixels around
    // that point gathered, as far as they showed the same surface.
    let uv = (vec2<f32>(pixel) + 0.5) / denoise.size;
    let motion = textureLoad(motion_vectors, pixel, 0).rg;
    let previous = (uv - motion) * denoise.size - 0.5;
    let corner = floor(previous);
    let fraction = previous - corner;
    var gathered = vec4(0.0);
    var frames = 0.0;
    var weight = 0.0;
    if denoise.reset < 0.5 {
        for (var i = 0; i < 4; i++) {
            let offset = vec2(i & 1, i >> 1);
            let tap = vec2<i32>(corner) + offset;
            if any(tap < vec2(0)) || any(tap >= vec2<i32>(size)) {
                continue;
            }
            let then = textureLoad(previous_surface, tap, 0);
            if then.z <= 0.0
                || abs(then.z - here.distance) > 0.1 * here.distance
                || dot(octahedral_decode(then.xy), here.normal) < 0.9
            {
                continue;
            }
            let bilinear = mix(vec2(1.0) - fraction, fraction, vec2<f32>(offset));
            let w = bilinear.x * bilinear.y;
            gathered += w * textureLoad(previous_light, tap, 0);
            frames += w * then.w;
            weight += w;
        }
    }

    var mean = light;
    var mean_square = light_luminance * light_luminance;
    var history = 0.0;
    if weight > 0.01 {
        gathered /= weight;
        history = min(frames / weight, MAX_HISTORY - 1.0);
        let blend = 1.0 / (history + 1.0);
        mean = mix(gathered.rgb, light, blend);
        mean_square = mix(gathered.a, mean_square, blend);
    }
    history += 1.0;

    let mean_luminance = luminance(mean);
    var variance = max(mean_square - mean_luminance * mean_luminance, 0.0);
    if history < 4.0 {
        // A few frames say little about the noise: assume a lot of it, so
        // the filter fills in what has only just come into view.
        variance = max(variance, 16.0 / history);
    }

    textureStore(surface_out, pixel, vec4(octahedral_encode(here.normal), here.distance, history));
    textureStore(light_out, pixel, vec4(mean, mean_square));
    textureStore(filter_out, pixel, vec4(mean, variance));
}

// One pass of the wavelet filter: 5x5 taps, `step` pixels apart, each
// weighted by how much its surface and its light look like the centre's.
fn a_trous(pixel: vec2<i32>, step: i32) -> vec4<f32> {
    let center = textureLoad(filter_in, pixel, 0);
    let here = textureLoad(surface, pixel, 0);
    if here.z <= 0.0 {
        return center;
    }
    let size = vec2<i32>(textureDimensions(filter_in));
    let normal = octahedral_decode(here.xy);

    // How much the distance changes from one pixel to the next on this
    // surface: the smaller step to either side, so an edge does not count.
    let last = size - vec2(1);
    let slope = max(
        min(
            abs(textureLoad(surface, min(pixel + vec2(1, 0), last), 0).z - here.z),
            abs(textureLoad(surface, max(pixel - vec2(1, 0), vec2(0)), 0).z - here.z),
        ),
        min(
            abs(textureLoad(surface, min(pixel + vec2(0, 1), last), 0).z - here.z),
            abs(textureLoad(surface, max(pixel - vec2(0, 1), vec2(0)), 0).z - here.z),
        ),
    );

    // The variance around the pixel, not only its own: a pixel whose samples
    // all came back black is not sure of that while its neighbours flicker.
    let gauss = array<f32, 2>(0.5, 0.25);
    var spread = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let tap = clamp(pixel + vec2(x, y), vec2(0), last);
            spread += gauss[abs(x)] * gauss[abs(y)] * textureLoad(filter_in, tap, 0).a;
        }
    }

    let center_luminance = luminance(center.rgb);
    let luminance_scale = 1.0 / (SIGMA_LUMINANCE * sqrt(max(spread, 0.0)) + 1.0e-4);
    let kernel = array<f32, 3>(0.375, 0.25, 0.0625);

    var sum = center.rgb * kernel[0] * kernel[0];
    var variance = center.a * kernel[0] * kernel[0] * kernel[0] * kernel[0];
    var total = kernel[0] * kernel[0];
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            if x == 0 && y == 0 {
                continue;
            }
            let offset = vec2(x, y) * step;
            let tap = pixel + offset;
            if any(tap < vec2(0)) || any(tap >= size) {
                continue;
            }
            let there = textureLoad(surface, tap, 0);
            if there.z <= 0.0 {
                continue;
            }
            let other = textureLoad(filter_in, tap, 0);
            let same_normal = pow(max(dot(normal, octahedral_decode(there.xy)), 0.0), NORMAL_POWER);
            let same_plane = exp(-abs(there.z - here.z)
                / (slope * length(vec2<f32>(offset)) + 1.0e-3 * here.z));
            let same_light = exp(-abs(luminance(other.rgb) - center_luminance) * luminance_scale);
            let w = kernel[abs(x)] * kernel[abs(y)] * same_normal * same_plane * same_light;
            sum += w * other.rgb;
            variance += w * w * other.a;
            total += w;
        }
    }
    return vec4(sum / total, variance / (total * total));
}

@compute @workgroup_size(8, 8, 1)
fn a_trous_1(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(filter_out)) {
        return;
    }
    textureStore(filter_out, id.xy, a_trous(vec2<i32>(id.xy), 1));
}

@compute @workgroup_size(8, 8, 1)
fn a_trous_2(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(filter_out)) {
        return;
    }
    textureStore(filter_out, id.xy, a_trous(vec2<i32>(id.xy), 2));
}

@compute @workgroup_size(8, 8, 1)
fn a_trous_4(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(filter_out)) {
        return;
    }
    textureStore(filter_out, id.xy, a_trous(vec2<i32>(id.xy), 4));
}

// The last pass, and the surface colour back in: the picture the rest of the
// frame carries on with.
@compute @workgroup_size(8, 8, 1)
fn a_trous_8_and_resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = id.xy;
    if any(pixel >= textureDimensions(filter_in)) {
        return;
    }
    let depth = textureLoad(depth_buffer, pixel, 0);
    if depth == 0.0 {
        return;
    }
    let here = resolve_surface(pixel, depth);
    let light = a_trous(vec2<i32>(pixel), 8).rgb;
    textureStore(filter_out, pixel, vec4(light * here.albedo + here.emissive, 1.0));
}
