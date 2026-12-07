// FSR 1 for HDR input, in three compute passes:
//
// 1. `taa`: temporal anti-aliasing at the render resolution. FSR 1 is spatial
//    and wants an anti-aliased picture; the frame it gets is jittered and
//    aliased.
// 2. `easu`: FSR 1's Edge Adaptive Spatial Upsampling to the output size.
// 3. `rcas`: FSR 1's Robust Contrast Adaptive Sharpening, into the output.
//
// All three work on colour squeezed into 0..1 with the reversible
// `c / (1 + max(c))`, as AMD recommends for HDR; `rcas` undoes it.
//
// EASU and RCAS follow `ffx_fsr1.h` (FidelityFX FSR 1.0, MIT licence,
// Copyright (c) 2021 Advanced Micro Devices, Inc.), in plain f32 with exact
// reciprocals instead of the bit-trick approximations.

struct Params {
    render_size: vec2<f32>,
    output_size: vec2<f32>,
    // The weight of the new frame in the history; 1 forgets it.
    blend: f32,
    // RCAS: 2^-stops, 1 is the strongest.
    sharpness: f32,
    // How far the camera jitter moved the picture this frame, in render
    // pixels: a sample drawn at pixel q shows the scene at q + 0.5 - jitter.
    jitter: vec2<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;

// --- taa ---
@group(0) @binding(1) var color: texture_2d<f32>;
@group(0) @binding(2) var depth: texture_2d<f32>;
@group(0) @binding(3) var motion: texture_2d<f32>;
@group(0) @binding(4) var history: texture_2d<f32>;
@group(0) @binding(5) var linear_clamp: sampler;
@group(0) @binding(6) var history_out: texture_storage_2d<rgba16float, write>;

// --- easu and rcas ---
@group(0) @binding(10) var source: texture_2d<f32>;
@group(0) @binding(11) var destination: texture_storage_2d<rgba16float, write>;

fn max3(c: vec3<f32>) -> f32 {
    return max(c.r, max(c.g, c.b));
}

fn squeeze(color: vec3<f32>) -> vec3<f32> {
    let c = max(color, vec3(0.0));
    return c / (1.0 + max3(c));
}

fn unsqueeze(c: vec3<f32>) -> vec3<f32> {
    return c / max(1.0 - max3(c), 1.0 / 65504.0);
}

fn to_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3(
        0.25 * c.r + 0.5 * c.g + 0.25 * c.b,
        0.5 * c.r - 0.5 * c.b,
        -0.25 * c.r + 0.5 * c.g - 0.25 * c.b,
    );
}

fn from_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

// Catmull-Rom filtered history from nine bilinear taps: sharper than one
// bilinear tap, which would blur the history a little more every frame.
fn sample_history(uv: vec2<f32>) -> vec3<f32> {
    let size = params.render_size;
    let position = uv * size;
    let center = floor(position - 0.5) + 0.5;
    let f = position - center;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let offset12 = w2 / w12;
    let texel = 1.0 / size;
    let p0 = (center - 1.0) * texel;
    let p3 = (center + 2.0) * texel;
    let p12 = (center + offset12) * texel;
    var sum = vec3(0.0);
    sum += textureSampleLevel(history, linear_clamp, vec2(p0.x, p0.y), 0.0).rgb * w0.x * w0.y;
    sum += textureSampleLevel(history, linear_clamp, vec2(p12.x, p0.y), 0.0).rgb * w12.x * w0.y;
    sum += textureSampleLevel(history, linear_clamp, vec2(p3.x, p0.y), 0.0).rgb * w3.x * w0.y;
    sum += textureSampleLevel(history, linear_clamp, vec2(p0.x, p12.y), 0.0).rgb * w0.x * w12.y;
    sum += textureSampleLevel(history, linear_clamp, vec2(p12.x, p12.y), 0.0).rgb * w12.x * w12.y;
    sum += textureSampleLevel(history, linear_clamp, vec2(p3.x, p12.y), 0.0).rgb * w3.x * w12.y;
    sum += textureSampleLevel(history, linear_clamp, vec2(p0.x, p3.y), 0.0).rgb * w0.x * w3.y;
    sum += textureSampleLevel(history, linear_clamp, vec2(p12.x, p3.y), 0.0).rgb * w12.x * w3.y;
    sum += textureSampleLevel(history, linear_clamp, vec2(p3.x, p3.y), 0.0).rgb * w3.x * w3.y;
    let weight = (w0.x + w12.x + w3.x) * (w0.y + w12.y + w3.y);
    return max(sum / weight, vec3(0.0));
}

@compute @workgroup_size(8, 8)
fn taa(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(params.render_size);
    let p = vec2<i32>(id.xy);
    if any(p >= size) {
        return;
    }
    // The 3x3 neighbourhood: its colour spread, its nearest surface, whose
    // motion keeps edges from trailing, and this frame's colour at the pixel
    // centre without the jitter. The jittered sample at the centre alone
    // follows the jitter, which changes direction every frame, and the clamp
    // below follows it into the history: thin and distant detail shook at
    // half the frame rate, magnified by EASU and sharpened by RCAS. Each
    // sample is weighted by how far the scene point it shows is from the
    // centre (a Gaussian fit of Blackman-Harris, about a pixel wide).
    var m1 = vec3(0.0);
    var m2 = vec3(0.0);
    var filtered = vec3(0.0);
    var filtered_weight = 0.0;
    var nearest_depth = -1.0;
    var nearest = p;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = clamp(p + vec2(x, y), vec2(0), size - 1);
            let c = to_ycocg(squeeze(textureLoad(color, q, 0).rgb));
            m1 += c;
            m2 += c * c;
            let offset = vec2<f32>(f32(x), f32(y)) - params.jitter;
            let w = exp(-2.29 * dot(offset, offset));
            filtered += c * w;
            filtered_weight += w;
            // Reversed Z: nearer is larger.
            let d = textureLoad(depth, q, 0).r;
            if d > nearest_depth {
                nearest_depth = d;
                nearest = q;
            }
        }
    }
    let current = filtered / filtered_weight;
    let mean = m1 / 9.0;
    let sigma = sqrt(max(m2 / 9.0 - mean * mean, vec3(0.0)));
    let low = min(mean - 1.25 * sigma, current);
    let high = max(mean + 1.25 * sigma, current);

    // Bevy's motion vectors are how far the pixel came, in texture coordinates.
    let uv = (vec2<f32>(p) + 0.5) / params.render_size;
    let previous = uv - textureLoad(motion, nearest, 0).xy;
    var blend = params.blend;
    if any(previous < vec2(0.0)) || any(previous > vec2(1.0)) {
        blend = 1.0;
    }
    let past = clamp(to_ycocg(sample_history(previous)), low, high);
    let result = mix(past, current, blend);
    textureStore(history_out, p, vec4(max(from_ycocg(result), vec3(0.0)), 1.0));
}

// --- EASU ---

fn easu_load(p: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(params.render_size);
    return textureLoad(source, clamp(p, vec2(0), size - 1), 0).rgb;
}

// Luma times 2.
fn easu_luma(c: vec3<f32>) -> f32 {
    return c.b * 0.5 + (c.r * 0.5 + c.g);
}

struct DirLen {
    dir: vec2<f32>,
    len: f32,
}

// Direction and length of an edge from the cross around one of the four
// texels nearest to the output pixel, weighted by its bilinear weight `w`.
fn easu_set(acc: DirLen, w: f32, la: f32, lb: f32, lc: f32, ld: f32, le: f32) -> DirLen {
    //    a
    //  b c d
    //    e
    var out = acc;
    let dc = ld - lc;
    let cb = lc - lb;
    var len_x = 1.0 / max(max(abs(dc), abs(cb)), 1e-30);
    let dir_x = ld - lb;
    out.dir.x += dir_x * w;
    len_x = clamp(abs(dir_x) * len_x, 0.0, 1.0);
    len_x *= len_x;
    out.len += len_x * w;

    let ec = le - lc;
    let ca = lc - la;
    var len_y = 1.0 / max(max(abs(ec), abs(ca)), 1e-30);
    let dir_y = le - la;
    out.dir.y += dir_y * w;
    len_y = clamp(abs(dir_y) * len_y, 0.0, 1.0);
    len_y *= len_y;
    out.len += len_y * w;
    return out;
}

struct Acc {
    color: vec3<f32>,
    weight: f32,
}

// One tap of the anisotropic, windowed lanczos-like kernel.
fn easu_tap(acc: Acc, off: vec2<f32>, dir: vec2<f32>, len: vec2<f32>, lob: f32, clp: f32, c: vec3<f32>) -> Acc {
    // Rotate the offset into the edge's frame, and scale it anisotropically.
    var v = vec2(off.x * dir.x + off.y * dir.y, off.x * -dir.y + off.y * dir.x);
    v *= len;
    let d2 = min(v.x * v.x + v.y * v.y, clp);
    // (25/16 * (2/5 * x^2 - 1)^2 - (25/16 - 1)) * (lob * x^2 - 1)^2
    var wb = 2.0 / 5.0 * d2 - 1.0;
    var wa = lob * d2 - 1.0;
    wb *= wb;
    wa *= wa;
    wb = 25.0 / 16.0 * wb - (25.0 / 16.0 - 1.0);
    let w = wb * wa;
    return Acc(acc.color + c * w, acc.weight + w);
}

@compute @workgroup_size(8, 8)
fn easu(@builtin(global_invocation_id) id: vec3<u32>) {
    let out_size = vec2<u32>(params.output_size);
    if any(id.xy >= out_size) {
        return;
    }
    // Where the output pixel's centre falls, in input texels.
    var pp = (vec2<f32>(id.xy) + 0.5) * (params.render_size / params.output_size) - 0.5;
    let fp = floor(pp);
    pp -= fp;
    let f0 = vec2<i32>(fp);
    // The 12-tap kernel:
    //    b c
    //  e f g h
    //  i j k l
    //    n o
    let b = easu_load(f0 + vec2(0, -1));
    let c = easu_load(f0 + vec2(1, -1));
    let e = easu_load(f0 + vec2(-1, 0));
    let f = easu_load(f0 + vec2(0, 0));
    let g = easu_load(f0 + vec2(1, 0));
    let h = easu_load(f0 + vec2(2, 0));
    let i = easu_load(f0 + vec2(-1, 1));
    let j = easu_load(f0 + vec2(0, 1));
    let k = easu_load(f0 + vec2(1, 1));
    let l = easu_load(f0 + vec2(2, 1));
    let n = easu_load(f0 + vec2(0, 2));
    let o = easu_load(f0 + vec2(1, 2));
    let bl = easu_luma(b);
    let cl = easu_luma(c);
    let el = easu_luma(e);
    let fl = easu_luma(f);
    let gl = easu_luma(g);
    let hl = easu_luma(h);
    let il = easu_luma(i);
    let jl = easu_luma(j);
    let kl = easu_luma(k);
    let ll = easu_luma(l);
    let nl = easu_luma(n);
    let ol = easu_luma(o);

    // The edge, accumulated over f, g, j, k with bilinear weights.
    var dl = DirLen(vec2(0.0), 0.0);
    dl = easu_set(dl, (1.0 - pp.x) * (1.0 - pp.y), bl, el, fl, gl, jl);
    dl = easu_set(dl, pp.x * (1.0 - pp.y), cl, fl, gl, hl, kl);
    dl = easu_set(dl, (1.0 - pp.x) * pp.y, fl, il, jl, kl, nl);
    dl = easu_set(dl, pp.x * pp.y, gl, jl, kl, ll, ol);
    var dir = dl.dir;
    // Normalise, with no direction at all close to zero.
    let dir2 = dir * dir;
    var dir_r = dir2.x + dir2.y;
    let zero = dir_r < 1.0 / 32768.0;
    dir_r = select(inverseSqrt(dir_r), 1.0, zero);
    dir.x = select(dir.x, 1.0, zero);
    dir *= dir_r;
    // From 0..2 to 0..1, shaped with a square.
    var len = dl.len * 0.5;
    len *= len;
    // Stretch the kernel from 1 horizontally or vertically to sqrt(2) on the
    // diagonal.
    let stretch = (dir.x * dir.x + dir.y * dir.y) / max(abs(dir.x), abs(dir.y));
    let len2 = vec2(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    // With more edge, the window goes from +/-sqrt(2) to a little beyond 2.
    let lob = 0.5 + ((1.0 / 4.0 - 0.04) - 0.5) * len;
    let clp = 1.0 / lob;

    // De-ringing: clamp to the four nearest texels.
    let min4 = min(min(f, g), min(j, k));
    let max4 = max(max(f, g), max(j, k));

    var acc = Acc(vec3(0.0), 0.0);
    acc = easu_tap(acc, vec2(0.0, -1.0) - pp, dir, len2, lob, clp, b);
    acc = easu_tap(acc, vec2(1.0, -1.0) - pp, dir, len2, lob, clp, c);
    acc = easu_tap(acc, vec2(-1.0, 1.0) - pp, dir, len2, lob, clp, i);
    acc = easu_tap(acc, vec2(0.0, 1.0) - pp, dir, len2, lob, clp, j);
    acc = easu_tap(acc, vec2(0.0, 0.0) - pp, dir, len2, lob, clp, f);
    acc = easu_tap(acc, vec2(-1.0, 0.0) - pp, dir, len2, lob, clp, e);
    acc = easu_tap(acc, vec2(1.0, 1.0) - pp, dir, len2, lob, clp, k);
    acc = easu_tap(acc, vec2(2.0, 1.0) - pp, dir, len2, lob, clp, l);
    acc = easu_tap(acc, vec2(2.0, 0.0) - pp, dir, len2, lob, clp, h);
    acc = easu_tap(acc, vec2(1.0, 0.0) - pp, dir, len2, lob, clp, g);
    acc = easu_tap(acc, vec2(1.0, 2.0) - pp, dir, len2, lob, clp, o);
    acc = easu_tap(acc, vec2(0.0, 2.0) - pp, dir, len2, lob, clp, n);
    let pixel = min(max4, max(min4, acc.color / acc.weight));
    textureStore(destination, vec2<i32>(id.xy), vec4(pixel, 1.0));
}

// --- RCAS ---

// At the limit of unnatural results.
const RCAS_LIMIT: f32 = 0.25 - 1.0 / 16.0;

fn rcas_load(p: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(params.output_size);
    return textureLoad(source, clamp(p, vec2(0), size - 1), 0).rgb;
}

@compute @workgroup_size(8, 8)
fn rcas(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(params.output_size);
    let p = vec2<i32>(id.xy);
    if any(p >= size) {
        return;
    }
    //    b
    //  d e f
    //    h
    let b = rcas_load(p + vec2(0, -1));
    let d = rcas_load(p + vec2(-1, 0));
    let e = rcas_load(p);
    let f = rcas_load(p + vec2(1, 0));
    let h = rcas_load(p + vec2(0, 1));
    // The ring's min and max, per channel.
    let mn4 = min(min(b, d), min(f, h));
    let mx4 = max(max(b, d), max(f, h));
    // The most negative lobe that neither darkens below 0 nor brightens above
    // 1 (the limiters).
    let hit_min = min(mn4, e) / max(4.0 * mx4, vec3(1e-6));
    let hit_max = (1.0 - max(mx4, e)) / min(4.0 * mn4 - 4.0, vec3(-1e-6));
    let lobe_rgb = max(-hit_min, hit_max);
    let lobe = max(-RCAS_LIMIT, min(max3(lobe_rgb), 0.0)) * params.sharpness;
    // Noise: less sharpening where the centre stands out from a flat ring.
    let bl = easu_luma(b);
    let dl = easu_luma(d);
    let el = easu_luma(e);
    let fl = easu_luma(f);
    let hl = easu_luma(h);
    let range = max(max(max(bl, dl), max(el, fl)), hl) - min(min(min(bl, dl), min(el, fl)), hl);
    var noise = abs(0.25 * (bl + dl + fl + hl) - el) / max(range, 1e-6);
    noise = -0.5 * clamp(noise, 0.0, 1.0) + 1.0;
    let lobe_denoised = lobe * noise;
    let pixel = (lobe_denoised * (b + d + f + h) + e) / (4.0 * lobe_denoised + 1.0);
    textureStore(destination, p, vec4(unsqueeze(clamp(pixel, vec3(0.0), vec3(0.999))), 1.0));
}
