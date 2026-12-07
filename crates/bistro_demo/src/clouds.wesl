// Volumetric clouds for the Bistro sky.
//
// Drawn on a dome around the camera, in the transparent pass, so only sky
// pixels are shaded (everything else fails the depth test). The fragment
// shader marches a spherical cloud layer and returns premultiplied radiance,
// which blends over Bevy's atmosphere.
//
// Distances are in kilometres, relative to the point on the ground below the
// camera.

import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::{view, globals},
};

struct CloudUniform {
    /// xyz: direction to the sun. w: 1 when the image is resolved over time
    /// (TAA or a temporal upscaler), so the ray offset may change every frame.
    sun_direction: vec4<f32>,
    /// Sunlight arriving at the cloud layer, in lux per colour channel.
    sun_light: vec4<f32>,
    moon_direction: vec4<f32>,
    moon_light: vec4<f32>,
    /// Sky light on the top and on the bottom of the layer, in nits.
    ambient_top: vec4<f32>,
    ambient_bottom: vec4<f32>,
    /// xyz: how far the wind has carried the clouds. w: slow change of shape.
    wind: vec4<f32>,
    /// x: cover (0..1), y: extinction per km at full density, z: view steps,
    /// w: light steps.
    params: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> cloud: CloudUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var noise_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var noise_sampler: sampler;

const PLANET_RADIUS: f32 = 6360.0;
const LAYER_BOTTOM: f32 = 1.5;
const LAYER_TOP: f32 = 3.7;
const LAYER_THICKNESS: f32 = LAYER_TOP - LAYER_BOTTOM;

/// One tile of the shape, detail and weather noise, in km.
const SHAPE_TILE: f32 = 9.0;
const DETAIL_TILE: f32 = 2.1;
const WEATHER_TILE: f32 = 61.0;

/// Longest stretch of the layer that is marched.
const MAX_SPAN: f32 = 24.0;
/// Clouds further than this are not drawn.
const FADE_END: f32 = 110.0;

const PI: f32 = 3.14159265;

fn remap01(value: f32, low: f32, high: f32) -> f32 {
    return clamp((value - low) / (high - low), 0.0, 1.0);
}

fn henyey_greenstein(cos_theta: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(1.0 + g2 - 2.0 * g * cos_theta, 1.5));
}

/// Forward and back lobe.
fn phase(cos_theta: f32, sharpness: f32) -> f32 {
    return mix(
        henyey_greenstein(cos_theta, -0.2 * sharpness),
        henyey_greenstein(cos_theta, 0.72 * sharpness),
        0.6,
    );
}

fn interleaved_gradient_noise(pixel: vec2<f32>, frame: u32) -> f32 {
    let p = pixel + 5.588238 * f32(frame % 64u);
    return fract(52.9829189 * fract(0.06711056 * p.x + 0.00583715 * p.y));
}

/// Height in the layer, 0 at the bottom and 1 at the top. `position` is
/// relative to the ground below the camera.
fn height_fraction(position: vec3<f32>) -> f32 {
    let from_centre = position + vec3(0.0, PLANET_RADIUS, 0.0);
    return (length(from_centre) - PLANET_RADIUS - LAYER_BOTTOM) / LAYER_THICKNESS;
}

/// Where the clouds are (a) and how high they reach (b): slow fields over
/// the map. They change over kilometres, so one lookup serves a view sample
/// and its light samples.
fn weather_at(position: vec3<f32>) -> vec4<f32> {
    let p = position + cloud.wind.xyz;
    return textureSampleLevel(
        noise_texture,
        noise_sampler,
        vec3(p.x / WEATHER_TILE, 0.37 + cloud.wind.w, p.z / WEATHER_TILE),
        0.0,
    );
}

/// Cloud density (0..1) without the fine detail.
fn base_density(position: vec3<f32>, height: f32, weather: vec4<f32>) -> f32 {
    if height <= 0.0 || height >= 1.0 {
        return 0.0;
    }
    let p = position + cloud.wind.xyz;
    let cover = clamp(cloud.params.x + (weather.a - 0.5) * 1.5, 0.0, 1.0);
    if cover <= 0.02 {
        return 0.0;
    }

    // Flat bases, and tops that reach higher where the cover is thick.
    let top = mix(0.35, 1.0, clamp(cover * 0.7 + weather.b * 0.5, 0.0, 1.0));
    let profile = smoothstep(0.0, 0.08, height) * (1.0 - smoothstep(top * 0.55, top, height));
    // The shape is at most 1, so below this there is nothing to look up.
    if profile <= 1.0 - cover {
        return 0.0;
    }

    let shape = textureSampleLevel(noise_texture, noise_sampler, p / SHAPE_TILE, 0.0).r;
    return remap01(shape * profile, 1.0 - cover, 1.0) * cover;
}

/// Cloud density (0..1) with the edges eroded by fine noise.
fn density(position: vec3<f32>, height: f32, weather: vec4<f32>) -> f32 {
    let base = base_density(position, height, weather);
    if base <= 0.0 {
        return 0.0;
    }
    let p = position + cloud.wind.xyz * 1.3;
    let detail = textureSampleLevel(noise_texture, noise_sampler, p / DETAIL_TILE, 0.0).g;
    // Wispy at the base, billowy higher up.
    let erosion = mix(detail, 1.0 - detail, clamp(height * 4.0, 0.0, 1.0));
    return remap01(base, erosion * 0.36, 1.0);
}

/// Optical depth from `position` toward a light.
fn light_depth(position: vec3<f32>, to_light: vec3<f32>, steps: i32, weather: vec4<f32>) -> f32 {
    var depth = 0.0;
    var travelled = 0.0;
    var segment = 0.09;
    for (var i = 0; i < steps; i += 1) {
        let p = position + to_light * (travelled + 0.5 * segment);
        depth += base_density(p, height_fraction(p), weather) * segment;
        travelled += segment;
        segment *= 2.0;
    }
    return depth * cloud.params.y;
}

/// Light that reaches a point through `depth`, with the light scattered more
/// than once approximated by wider, weaker lobes (Wrenninge et al.).
fn scattered(depth: f32, phases: vec3<f32>) -> f32 {
    return phases.x * exp(-depth)
        + 0.6 * phases.y * exp(-0.45 * depth)
        + 0.36 * phases.z * exp(-0.2 * depth);
}

fn phase_lobes(cos_theta: f32) -> vec3<f32> {
    return vec3(phase(cos_theta, 1.0), phase(cos_theta, 0.5), phase(cos_theta, 0.25));
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let direction = normalize(in.world_position.xyz - view.world_position);
    if direction.y <= 0.0 {
        discard;
    }

    // Where the ray enters and leaves the layer, from below.
    let altitude = clamp(view.world_position.y * 0.001, 0.0, LAYER_BOTTOM - 0.1);
    let radius = PLANET_RADIUS + altitude;
    let b = radius * direction.y;
    let bottom = PLANET_RADIUS + LAYER_BOTTOM;
    let top = PLANET_RADIUS + LAYER_TOP;
    let enter = -b + sqrt(b * b + (bottom - radius) * (bottom + radius));
    let leave = -b + sqrt(b * b + (top - radius) * (top + radius));
    if enter >= FADE_END {
        discard;
    }
    // Distant clouds sink into the haze: the sky behind shows through.
    let fade = exp(-enter * 0.02) * (1.0 - smoothstep(0.55 * FADE_END, FADE_END, enter));

    let steps = i32(cloud.params.z);
    let light_steps = i32(cloud.params.w);
    let span = min(leave - enter, MAX_SPAN);
    let stride = span / f32(steps);
    let frame = select(0u, globals.frame_count, cloud.sun_direction.w > 0.5);
    let offset = interleaved_gradient_noise(in.position.xy, frame);

    let origin = vec3(0.0, altitude, 0.0);
    let sun_phases = phase_lobes(dot(direction, cloud.sun_direction.xyz));
    let moon_phases = phase_lobes(dot(direction, cloud.moon_direction.xyz));
    let sun_on = cloud.sun_light.w > 0.0;
    let moon_on = cloud.moon_light.w > 0.0;
    let extinction = cloud.params.y;

    var radiance = vec3(0.0);
    var transmittance = 1.0;
    for (var i = 0; i < steps; i += 1) {
        let position = origin + direction * (enter + (f32(i) + offset) * stride);
        let height = height_fraction(position);
        if height <= 0.0 || height >= 1.0 {
            continue;
        }
        let weather = weather_at(position);
        let amount = density(position, height, weather);
        if amount <= 0.0 {
            continue;
        }

        var light = mix(cloud.ambient_bottom.rgb, cloud.ambient_top.rgb, sqrt(clamp(height, 0.0, 1.0)));
        if sun_on {
            let depth = light_depth(position, cloud.sun_direction.xyz, light_steps, weather);
            light += cloud.sun_light.rgb * scattered(depth, sun_phases);
        }
        if moon_on {
            let depth = light_depth(position, cloud.moon_direction.xyz, light_steps, weather);
            light += cloud.moon_light.rgb * scattered(depth, moon_phases);
        }

        // Light scattered toward the eye over this step (Hillaire's
        // energy-conserving form: it does not depend on the step length).
        let through = exp(-amount * extinction * stride);
        radiance += transmittance * light * (1.0 - through);
        transmittance *= through;
        if transmittance < 0.01 {
            transmittance = 0.0;
            break;
        }
    }

    let alpha = (1.0 - transmittance) * fade;
    if alpha <= 0.0005 {
        discard;
    }
    return vec4(radiance * fade * view.exposure, alpha);
}
