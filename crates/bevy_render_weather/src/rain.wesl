// Rain streaks, drawn on spheres around the camera (see rain.rs).
//
// Every fragment of a shell is a point in the world. The streaks are laid
// out around the vertical line through the camera: columns by the angle
// round it, drops by the height, falling with time. A wind leans them.

import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::{view, globals, lights},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    shadows::sample_directional_cascade,
};

struct RainUniform {
    /// rgb: what a streak sends to the eye, in nits. a: how much it hides.
    light: vec4<f32>,
    /// xy: drift (world x, z) per metre fallen. z: fall speed, m/s.
    /// w: how hard it rains, 0 to 1.
    fall: vec4<f32>,
    /// xyz: the direction to the cover light. w: 1 while it is on.
    cover: vec4<f32>,
    /// rgb: the mist's own light, in nits. a: the fog's density times the
    /// depth of the layer of mist.
    veil: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> rain: RainUniform;

const TAU: f32 = 6.2831853;
/// Columns round the camera on every shell: each is about 13 pixels wide in
/// a 900-line picture, and a streak takes the middle of one.
const COLUMNS: f32 = 640.0;
/// A sphere this far out or further is the veil, not rain.
const VEIL_FROM: f32 = 100.0;
/// The innermost shell's radius, as in rain.rs.
const FIRST_SHELL: f32 = 1.5;

fn hash(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

/// How many places the cover is looked at for one point, and over how wide
/// a disc round it, in metres (its radius). Wide enough for some leaves and
/// some gaps of a crown; no wider, or rain comes in under the edge of a
/// roof by as much.
const COVER_TAPS: u32 = 8u;
const COVER_DISC: f32 = 0.75;

/// How much of the sky is open above `position`: 1 in the open, 0 under a
/// roof, and under a tree the share of its crown that is gaps. It is taken
/// over a disc and not at the point: one look says "leaf" or "gap" and
/// chops a streak into dashes under a crown, where what is wanted is how
/// much rain a crown lets through. `turn` turns the disc's places, so that
/// two streaks do not ask at the same ones.
fn open_sky(position: vec3<f32>, frag_coord: vec2<f32>, turn: f32) -> f32 {
    if rain.cover.w < 0.5 {
        return 1.0;
    }
    let count = lights.n_directional_lights;
    for (var i: u32 = 0u; i < count; i = i + 1u) {
        let light = &lights.directional_lights[i];
        if ((*light).flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) == 0u {
            continue;
        }
        // The cover light is the one that points this way, to within two
        // degrees. Not to within a hair: the two directions are worked out
        // on different sides of the CPU and the GPU, and once the light
        // leaned with the wind a hair was too little on one driver (RADV),
        // where no light was found and it rained under every roof.
        if dot((*light).direction_to_light, rain.cover.xyz) < 0.9994 {
            continue;
        }
        // Two directions across the light's own, which is near enough up.
        let across = normalize(cross(rain.cover.xyz, vec3<f32>(0.0, 0.0, 1.0)));
        let along = cross(rain.cover.xyz, across);
        var open = 0.0;
        for (var tap: u32 = 0u; tap < COVER_TAPS; tap = tap + 1u) {
            // A sunflower's seeds: the disc evenly, from the middle out.
            let out = COVER_DISC * sqrt((f32(tap) + 0.5) / f32(COVER_TAPS));
            let angle = f32(tap) * 2.3999632 + turn;
            let at = position + (across * cos(angle) + along * sin(angle)) * out;
            open += sample_directional_cascade(
                i,
                0u,
                vec4<f32>(at, 1.0),
                rain.cover.xyz,
                frag_coord,
            );
        }
        return open / f32(COVER_TAPS);
    }
    return 1.0;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let amount = rain.fall.w;
    let position = in.world_position.xyz;
    let from_eye = position - view.world_position;
    let radius = length(from_eye);

    if radius > VEIL_FROM {
        // The mist over the sky: the whole layer along the horizon, the
        // short way out of it straight up.
        let up = max(from_eye.y / radius, 0.02);
        let hidden = 1.0 - exp(-rain.veil.a / up);
        return vec4<f32>(rain.veil.rgb * view.exposure * hidden, hidden);
    }

    // Straight up and straight down the columns run together.
    let steep = abs(from_eye.y) / radius;
    let level = 1.0 - smoothstep(0.7, 0.93, steep);
    if amount <= 0.0 || level <= 0.0 {
        discard;
    }

    // Which shell this is: 0 for the nearest.
    let shell = round(log2(radius / FIRST_SHELL));

    // A drop that drifts as it falls keeps this point: sheared space.
    let upright = from_eye.xz + rain.fall.xy * from_eye.y;
    let around = atan2(upright.y, upright.x) / TAU * COLUMNS + shell * 17.37;
    let column = floor(around);
    let across = abs(fract(around) - 0.5);
    let seed = hash(vec2<f32>(column, shell));

    // More columns carry drops as the rain gets heavier, but never nearly
    // all of them: streaks in every column are no streaks, they are a veil.
    if hash(vec2<f32>(column + 0.5, shell + 7.0)) > mix(0.25, 0.75, amount) {
        discard;
    }

    // Near drops are thick and blurred, far ones a hair.
    let width = mix(0.2, 0.1, shell / 4.0);
    let thin = 1.0 - smoothstep(width * 0.4, width, across);
    if thin <= 0.0 {
        discard;
    }

    let speed = rain.fall.z * (0.75 + 0.5 * seed);
    // Metres between one drop and the next in a column.
    let spacing = mix(3.0, 1.8, amount) * (0.7 + 0.6 * hash(vec2<f32>(column, shell + 3.0)));
    let height = position.y + globals.time * speed;
    let along = fract(height / spacing + seed * 31.0);
    // The streak a drop leaves in a sixteenth of a second, as a share of
    // the spacing. Its head is the lower end. Seen from above or below a
    // falling drop comes at the eye or goes from it and its streak is short:
    // on a sphere the same length would be drawn longer the steeper one
    // looks, long scratches across the ground from a balcony.
    let streak = clamp(speed / 16.0, 0.2, 0.8) / spacing * max(1.0 - steep * steep, 0.08);
    let lit = smoothstep(0.0, streak * 0.25, along) * (1.0 - smoothstep(streak * 0.5, streak, along));
    if lit <= 0.0 {
        discard;
    }

    // Under a crown that is half gaps, half the streaks: each column has
    // its own share of open sky at which its drops get through, so the rain
    // thins under a tree and does not just grow faint.
    let sky = open_sky(position, in.position.xy, seed * TAU);
    let gets_through = mix(0.2, 0.8, hash(vec2<f32>(column + 0.25, shell + 11.0)));
    let open = smoothstep(gets_through - 0.2, gets_through + 0.2, sky);
    // The near shells are few drops close by: fainter, or they would be bars.
    let near = mix(0.45, 1.0, clamp(shell / 2.0, 0.0, 1.0));
    // Heavy rain comes in sheets: bands of it round the eye, thicker and
    // thinner, that the wind moves on.
    let sheet = 0.6 + 0.4 * sin(around * 0.049 + globals.time * 1.3 + shell * 2.1);
    let gust = mix(1.0, sheet, amount);
    let alpha = lit * thin * level * near * open * gust * rain.light.a;
    return vec4<f32>(rain.light.rgb * view.exposure * alpha, alpha * 0.5);
}
