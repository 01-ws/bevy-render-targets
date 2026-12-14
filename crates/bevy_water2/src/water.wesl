// The surface of water (see lib.rs).
//
// Bevy's StandardMaterial does the lighting: the sun's glint, shadows, the
// sky's light, fog, and what is under the water seen through it and bent
// (screen-space transmission). This shader gives it the things that make it
// water: a swell that moves the surface and eases over shallow ground, water
// that fills a space, a normal that ripples and flows, the real depth of
// water behind each pixel, foam, rain, light in the water, and the mirror
// picture of the scene.
//
// The swell is the sum swell.rs works out for the game: the same waves, the
// same clock, the same ground. Change one and change the other.

import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, FragmentOutput, decompress_vertex},
    mesh_functions,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    mesh_view_bindings::{view, globals, lights, view_transmission_texture, view_transmission_sampler},
    view_transformations::{position_world_to_clip, position_world_to_view, depth_ndc_to_view_z},
};

@if(DEPTH_PREPASS)
import bevy_pbr::prepass::utils::prepass_depth;

struct WaterUniform {
    /// xy: the flow (world X and Z), m/s. z: the larger ripples' size, m.
    /// w: how steep the ripples are.
    flow: vec4<f32>,
    /// x: foam, 0 to 1. y: rain, 0 to 1. z: 0 with no mirror picture, 1
    /// with one, 2 with one that has the sky drawn in it. w: how far ripples
    /// push the mirror picture about.
    look: vec4<f32>,
    /// rgb: the colour of the water's own body, what it scatters back.
    /// a: how far one sees into it, in metres.
    body: vec4<f32>,
    /// Each wave of the swell. xy: where it runs to. z: its wave number.
    /// w: its amplitude, in metres.
    waves: array<vec4<f32>, 8>,
    /// The same waves. x: how sharp. y: how fast its angle turns. z: where
    /// it starts. w: the depth of water it first feels the ground at.
    turning: array<vec4<f32>, 8>,
    /// xy: half the sheet's width and length. z: what the ground texture
    /// holds: 0 nothing, 1 the bed's height, 2 water that fills. w: how
    /// high the swell stands, in metres.
    sheet: vec4<f32>,
    /// The ground texture's grid. xy: the world X and Z of its corner.
    /// z: cells a metre.
    grid: vec4<f32>,
    /// The rings on the water (rings.rs). xy: the world X and Z of each
    /// one's middle. z: when it began. w: its strength; 0 is no ring.
    rings: array<vec4<f32>, 32>,
}

/// How many waves the swell has, and how many of them move the surface: the
/// shorter ones only tilt its shading (swell.rs).
const WAVES: i32 = 8;
const CARRIED: i32 = 5;
/// swell.rs has these three: the share of its height a wave has left at the
/// shore, how high it runs up dry ground, and the deepest water is said to
/// be.
const AT_SHORE: f32 = 0.35;
const RUN_UP: f32 = 0.5;
const DEEP: f32 = 100.0;
/// fill.rs: under this depth a cell of filling water is dry.
const DRY: f32 = 0.004;
/// The most water, in metres, that what is seen through the surface is bent
/// by.
const BEND_MOST: f32 = 0.6;
/// The depth of water, in metres, over which the surface comes in at its
/// edge.
const SOFT_EDGE: f32 = 0.035;
/// rings.rs: how many rings a sheet keeps and how long one lasts, in
/// seconds. The clock they are timed by starts again every hour.
const RINGS: i32 = 32;
const RING_LIFE: f32 = 7.0;
const CLOCK_TURNS: f32 = 3600.0;
/// How fast a ring widens, in metres a second, and how long its waves are.
const RING_SPEED: f32 = 1.1;
const RING_WAVE: f32 = 0.8;

/// What the swell has done to the water at a place.
struct Moved {
    /// How far the water is from where it rests.
    by: vec3<f32>,
    /// The slope of the surface, before the squeeze.
    slope: vec2<f32>,
    /// How much the surface is drawn together: near 1 a crest would fold.
    squeeze: f32,
    /// How fast the surface is rising, in metres a second.
    rate: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> water: WaterUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var ripple_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var ripple_sampler: sampler;
// Read with the ripples' sampler: there is no sampler to spare (lib.rs).
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var mirror_texture: texture_2d<f32>;
// The bed's height, or water that fills. Read texel by texel.
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var ground_texture: texture_2d<f32>;
// What foam is drawn with (foam.rs): its lace in red, its body in green,
// its patches in blue. Read with the ripples' sampler.
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var foam_texture: texture_2d<f32>;

/// The ground texture between the middles of the four cells about `grid`
/// (in cells, from the grid's corner), as bed.rs reads its bed.
fn ground_between(grid: vec2<f32>) -> vec4<f32> {
    let most = vec2<i32>(textureDimensions(ground_texture)) - vec2<i32>(1);
    let start = grid - 0.5;
    let low = floor(start);
    let share = start - low;
    let cell = vec2<i32>(low);
    let a = textureLoad(ground_texture, clamp(cell, vec2<i32>(0), most), 0);
    let b = textureLoad(ground_texture, clamp(cell + vec2<i32>(1, 0), vec2<i32>(0), most), 0);
    let c = textureLoad(ground_texture, clamp(cell + vec2<i32>(0, 1), vec2<i32>(0), most), 0);
    let d = textureLoad(ground_texture, clamp(cell + vec2<i32>(1, 1), vec2<i32>(0), most), 0);
    let near = a + (b - a) * share.x;
    let far = c + (d - c) * share.x;
    return near + (far - near) * share.y;
}

/// How deep the water is at rest over `at` (world X and Z) with its level
/// at `level`: under 0 over dry ground. Deep where the sheet has no bed.
fn depth_at(at: vec2<f32>, level: f32) -> f32 {
    if water.sheet.z < 0.5 || water.sheet.z > 1.5 {
        return DEEP;
    }
    let ground = ground_between((at - water.grid.xy) * water.grid.z).x;
    return min(level - ground, DEEP);
}

/// The share of its height a wave has left in water `depth` deep, where
/// `reach` is the depth it first feels the ground at (swell.rs).
fn ease(depth: f32, reach: f32) -> f32 {
    if depth >= 0.0 {
        let share = clamp(depth / reach, 0.0, 1.0);
        return AT_SHORE + (1.0 - AT_SHORE) * share * share * (3.0 - 2.0 * share);
    }
    let share = clamp(-depth / RUN_UP, 0.0, 1.0);
    return AT_SHORE * (1.0 - share * share * (3.0 - 2.0 * share));
}

/// What the first `count` waves do to the water that rests at `rest`, where
/// it is `depth` deep.
fn swell(rest: vec2<f32>, time: f32, count: i32, depth: f32) -> Moved {
    var moved: Moved;
    moved.by = vec3<f32>(0.0);
    moved.slope = vec2<f32>(0.0);
    moved.squeeze = 0.0;
    moved.rate = 0.0;
    for (var index = 0; index < count; index = index + 1) {
        let wave = water.waves[index];
        let turning = water.turning[index];
        let angle = wave.z * dot(wave.xy, rest) - turning.y * time + turning.z;
        let up = sin(angle);
        let along = cos(angle);
        let height = wave.w * ease(depth, turning.w);
        let reach = turning.x * height;
        moved.by += vec3<f32>(wave.x * reach * along, height * up, wave.y * reach * along);
        moved.slope += wave.xy * (wave.z * height * along);
        moved.squeeze += turning.x * wave.z * height * up;
        moved.rate -= height * turning.y * along;
    }
    return moved;
}

/// The sheet's vertices, moved by the swell, or set on the water that
/// fills. Everything else is as Bevy's own mesh vertex shader has it.
@vertex
fn vertex(vertex_in: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let vertex = decompress_vertex(vertex_in, vertex_in.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_in.instance_index);
    let rest = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    var place = rest.xyz;
    var normal = vec3<f32>(0.0, 1.0, 0.0);

    if water.sheet.z > 1.5 {
        // Water that fills: this point is the middle of a cell, and the
        // cell says how high the water stands.
        let cells = vec2<i32>(textureDimensions(ground_texture));
        let most = cells - vec2<i32>(1);
        let cell = clamp(vec2<i32>(vertex.uv * vec2<f32>(cells)), vec2<i32>(0), most);
        place.y = textureLoad(ground_texture, cell, 0).x;
        let east = textureLoad(ground_texture, min(cell + vec2<i32>(1, 0), most), 0).x;
        let west = textureLoad(ground_texture, max(cell - vec2<i32>(1, 0), vec2<i32>(0)), 0).x;
        let south = textureLoad(ground_texture, min(cell + vec2<i32>(0, 1), most), 0).x;
        let north = textureLoad(ground_texture, max(cell - vec2<i32>(0, 1), vec2<i32>(0)), 0).x;
        // A fall is steep, and the edge of the water steeper: neither is
        // taken for more than it is worth.
        let slope = clamp(vec2<f32>(east - west, south - north) * 0.5 * water.grid.z, vec2<f32>(-1.5), vec2<f32>(1.5));
        normal = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    } else if all(abs(vertex.position.xz) <= water.sheet.xy + vec2<f32>(0.01)) {
        // Within the sheet. Past it is the skirt of an endless sheet,
        // which stays level.
        let moved = swell(rest.xz, globals.time, CARRIED, depth_at(rest.xz, rest.y));
        place += moved.by;
        normal = normalize(vec3<f32>(-moved.slope.x, 1.0 - moved.squeeze, -moved.slope.y));
    }

    out.world_position = vec4<f32>(place, rest.w);
    out.position = position_world_to_clip(out.world_position.xyz);
@if(VERTEX_NORMALS)
    out.world_normal = normal;
@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;
@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        vertex_in.instance_index
    );
@if(VERTEX_COLORS)
    out.color = vertex.color;
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_in.instance_index;
@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_in.instance_index, world_from_local[3]);
    return out;
}

fn hash(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

/// The slope a ring of rain leaves: drops land in a grid of cells, one to a
/// cell at a time, and each ring widens and dies.
fn rain_rings(at: vec2<f32>, time: f32) -> vec2<f32> {
    var slope = vec2<f32>(0.0);
    for (var layer = 0; layer < 3; layer = layer + 1) {
        let cell_size = 0.3 + 0.17 * f32(layer);
        let scaled = at / cell_size + f32(layer) * 13.7;
        let cell = floor(scaled);
        let seed = hash(cell + f32(layer) * 7.1);
        let centre = vec2<f32>(hash(cell + 1.3), hash(cell + 2.7)) - 0.5;
        let from_drop = fract(scaled) - 0.5 - centre * 0.4;
        let distance = length(from_drop);
        // A drop's life, 0 to 1, each cell on its own clock.
        let age = fract(time * (0.8 + 0.5 * seed) + seed * 17.0);
        let ring = distance - age * 0.45;
        let wave = sin(ring * 55.0) * exp(-abs(ring) * 22.0) * (1.0 - age);
        slope += from_drop / max(distance, 1e-3) * wave;
    }
    return slope * 0.3;
}

/// What the rings on the water do at `at`. xy: the slope they add. z: the
/// foam they leave, where the water was churned a moment ago.
fn rings_at(at: vec2<f32>, time: f32) -> vec3<f32> {
    var slope = vec2<f32>(0.0);
    var churned = 0.0;
    for (var index = 0; index < RINGS; index = index + 1) {
        let ring = water.rings[index];
        if ring.w <= 0.0 {
            continue;
        }
        var age = time - ring.z;
        if age < 0.0 {
            age += CLOCK_TURNS;
        }
        if age > RING_LIFE {
            continue;
        }
        let from_middle = at - ring.xy;
        let distance = length(from_middle);
        // A few waves, behind a front that widens, in a band that widens
        // too; all of it dies with time and with the distance it has gone.
        let behind = distance - (0.3 + RING_SPEED * age);
        let band = 0.5 + 0.3 * age;
        let waves = sin(behind * 6.2832 / RING_WAVE) * exp(-behind * behind / (band * band));
        let left = ring.w * (1.0 - age / RING_LIFE) / sqrt(1.0 + distance);
        slope += from_middle / max(distance, 1e-3) * waves * left * 0.45;
        churned += ring.w * exp(-age * 0.9) * (1.0 - smoothstep(0.0, 0.7 + 0.5 * age, distance));
    }
    return vec3<f32>(slope, churned);
}

/// Foam at a place.
struct Foam {
    /// How much of the pixel it whitens.
    cover: f32,
    /// How thick it is there: 1 is closed foam, near 0 a film of lace.
    thick: f32,
    /// How bright it is, a lump to a bubble.
    shade: f32,
    /// How its lumps tilt the surface.
    bump: vec2<f32>,
}

/// What foam looks like at `at` (metres, in the water that carries it).
/// `made` is how much has just been made there and `left` how much is left
/// of older foam, each 0 to 1. New foam is a closed white mass; as it ages
/// its bubbles burst and it is lace, the films between them, and then
/// nothing. `push` is the ripples' slope: it moves the pattern about a
/// little.
fn foam_at(at: vec2<f32>, made: f32, left: f32, push: vec2<f32>, time: f32) -> Foam {
    // The pattern is read twice, at two sizes, the second turned against
    // the first so that no line of the one lies along a line of the other.
    // Each drifts its own way, so the foam changes as it goes and is not a
    // print carried along.
    // A tile of the pattern is 1.8 m at the first size and 0.8 m at the
    // second: bubbles from a hand's width down to a fingertip.
    let first_at = at * 0.55 + push * 0.03 + vec2<f32>(time * 0.005, time * 0.002);
    let turned = vec2<f32>(at.x * 0.8 - at.y * 0.6, at.x * 0.6 + at.y * 0.8);
    let second_at = turned * 1.27 - push * 0.02 + vec2<f32>(-time * 0.004, time * 0.007);
    let one = textureSample(foam_texture, ripple_sampler, first_at);
    let two = textureSample(foam_texture, ripple_sampler, second_at);
    // Foam lies in rags: there is more of it here and less there.
    let blotch = textureSample(foam_texture, ripple_sampler, at * 0.047 + vec2<f32>(0.0, time * 0.002)).b;
    let ragged = 0.45 + 1.1 * blotch;
    let much = clamp(max(made, left) * ragged, 0.0, 1.0);
    let fresh = clamp(made * ragged, 0.0, 1.0);

    // Lace: the films of the larger bubbles and of the smaller ones. Each
    // channel is spread evenly over its range (foam.rs), so the share of
    // the surface over a threshold is known: for the larger of two it is
    // 1 less the threshold squared, nearly.
    let lace = max(one.r, two.r * 0.92);
    let share = clamp(much * 1.15, 0.0, 0.97);
    let over = sqrt(0.92 * (1.0 - share));
    // The last of it is faint as well as sparse.
    var films = smoothstep(over - 0.05, over + 0.05, lace) * (0.35 + 0.65 * smoothstep(0.05, 0.45, much))
        * smoothstep(0.0, 0.06, much);
    // The body: fresh foam closes the holes, the tops of its lumps first.
    let body = one.g * 0.55 + two.g * 0.45;
    let top = 1.3 - 1.6 * fresh;
    var closed = smoothstep(top - 0.07, top + 0.07, body);

    // Far off a pixel holds many bubbles, and the texture has blurred to
    // its mean: the foam is then as much of the pixel as there is of it.
    // (The sampler reads up to sixteen texels along the long way of a
    // pixel seen at a low angle, so it is the short way that counts.)
    let across = length(dpdx(first_at));
    let down = length(dpdy(first_at));
    let texels = max(min(across, down), max(across, down) / 16.0) * 512.0;
    let far = smoothstep(5.0, 30.0, texels);
    films = mix(films, share * 0.8, far);
    closed = mix(closed, smoothstep(0.25, 0.95, fresh), far);

    var foam: Foam;
    foam.cover = max(films * 0.92, closed);
    foam.thick = clamp(closed * (0.6 + 0.4 * body) + films * (1.0 - closed) * 0.3, 0.0, 1.0);
    foam.shade = 0.86 + 0.14 * body;
    foam.bump = (vec2<f32>(one.g, two.g) - 0.5) * 0.5 * closed * (1.0 - far);
    return foam;
}

/// The ripples' slope at `at` (in tiles of the ripple texture).
fn ripple_slope(at: vec2<f32>) -> vec2<f32> {
    return textureSample(ripple_texture, ripple_sampler, at).xy * 2.0 - 1.0;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let position = in.world_position.xyz;
    let time = globals.time;
    let per_metre = 1.0 / water.flow.z;
    let fills = water.sheet.z > 1.5;

    let to_eye = view.world_position - position;
    let distance = length(to_eye);
    let towards_eye = to_eye / distance;

    // The level the sheet rests at: its entity's height.
    var level = position.y;
@if(VERTEX_OUTPUT_INSTANCE_INDEX) {
    level = mesh_functions::get_world_from_local(in.instance_index)[3].y;
}

    // What the water is doing at this pixel.
    var rest = position.xz;
    var sea: Moved;
    sea.by = vec3<f32>(0.0);
    sea.slope = vec2<f32>(0.0);
    sea.squeeze = 0.0;
    sea.rate = 0.0;
    // Whitecaps come in groups, as the wind does: the sea breaks a little
    // sooner here and a little later there.
    // And a crest does not break along a ruled line: its edge is torn.
    let gust = (textureSample(foam_texture, ripple_sampler, position.xz * 0.011 + vec2<f32>(time * 0.0015, 0.0)).b - 0.5) * 0.14
        + (textureSample(foam_texture, ripple_sampler, position.xz * 0.13 + vec2<f32>(0.0, time * 0.004)).g - 0.5) * 0.11;
    // Which way and how fast the water runs here, and how much of it
    // stands over the ground (DEEP where that is not known).
    var run = water.flow.xy;
    var column = DEEP;
    var bed_depth = DEEP;
    var trail = 0.0;
    if fills {
        // Water that fills: its cells say.
        let filled = ground_between(in.uv * vec2<f32>(textureDimensions(ground_texture)));
        column = filled.y;
        run = filled.zw;
        // Dry ground with no water beside it has no surface over it.
        if column <= 0.0 {
            discard;
        }
        let facing_up = normalize(in.world_normal);
        sea.slope = -facing_up.xz / max(facing_up.y, 0.3);
    } else {
        // The swell. A wave carries water sideways, so the water here
        // rests somewhere else: two steps back find where. Then all the
        // waves shade it, the short ones too.
        bed_depth = depth_at(position.xz, level);
        rest = position.xz - swell(rest, time, CARRIED, bed_depth).by.xz;
        rest = position.xz - swell(rest, time, CARRIED, bed_depth).by.xz;
        sea = swell(rest, time, WAVES, bed_depth);
        if bed_depth < DEEP {
            column = bed_depth + sea.by.y;
        }
        // Foam does not go when the crest that made it has passed: where
        // the surface was drawn together in the last two seconds there is
        // still some, less the longer ago.
        if water.sheet.w > 0.0 {
            for (var back = 1; back <= 5; back = back + 1) {
                let then = swell(rest, time - 0.38 * f32(back), CARRIED, bed_depth).squeeze + gust;
                trail = max(trail, smoothstep(0.26, 0.4, then) * exp(-0.42 * f32(back)));
            }
        }
    }
    let speed = length(run);

    // Ripples, riding the swell.
    var slope = vec2<f32>(0.0);
    if fills {
        // The water runs a different way in every cell, and one picture
        // cannot be slid every way at once: two are, each for a moment
        // before it is drawn too far out of shape, and one fades in as the
        // other fades out.
        let turn = 1.6;
        let one = fract(time / turn);
        let other = fract(time / turn + 0.5);
        let first = ripple_slope((position.xz - run * (one - 0.5) * turn) * per_metre);
        let second = ripple_slope((position.xz - run * (other - 0.5) * turn) * per_metre + vec2<f32>(0.37, 0.11));
        let fine = ripple_slope((position.xz - run * (one - 0.5) * turn) * per_metre * 2.73);
        // Still water in a tank is nearly flat; running water is rough.
        let rough = 0.35 + clamp(speed / 1.5, 0.0, 1.0);
        slope = (mix(first, second, abs(2.0 * one - 1.0)) + fine * 0.5) * water.flow.w * rough;
    } else {
        // Two layers. The flow carries both; each also drifts a little on
        // its own, so still water is not a still picture.
        let long_at = (rest - (run + vec2<f32>(0.05, 0.03)) * time) * per_metre;
        let short_at = (rest - (run * 1.35 + vec2<f32>(-0.04, 0.07)) * time) * per_metre * 2.73
            + vec2<f32>(0.37, 0.11);
        slope = (ripple_slope(long_at) + ripple_slope(short_at) * 0.6) * water.flow.w;
    }
    if water.look.y > 0.0 {
        // Rings blur into chop at a distance.
        slope += rain_rings(position.xz, time) * water.look.y / (1.0 + distance * 0.08);
    }
    // What has moved through the water, or fallen into it.
    let stirred = rings_at(position.xz, time);
    slope += stirred.xy;
    var normal = normalize(vec3<f32>(-sea.slope.x - slope.x, 1.0 - sea.squeeze, -sea.slope.y - slope.y));

    // How much water is behind this pixel: along the line of sight, and
    // straight down.
    var through = pbr_input.material.thickness;
    var deep = through;
@if(DEPTH_PREPASS) {
    let bed = depth_ndc_to_view_z(prepass_depth(in.position, 0u));
    let surface = position_world_to_view(position).z;
    through = max(surface - bed, 0.0) * distance / max(-surface, 1e-3);
    deep = through * abs(towards_eye.y);
    // Bevy bends what is seen through the water by this thickness, and
    // reads the bent place out of the picture of the frame. Through metres
    // of water under a tilted wave the bent place is off the picture, and
    // its last row of pixels is drawn out into streaks. So the bend is that
    // of 60 cm of water at most, and goes to nearly none towards the
    // picture's edges. The water still absorbs as all of it: what it
    // absorbs over is made shorter by the same share.
    let in_view = (in.position.xy - view.viewport.xy) / view.viewport.zw;
    let from_edge = min(min(in_view.x, 1.0 - in_view.x), min(in_view.y, 1.0 - in_view.y));
    let bent = min(through, BEND_MOST) * max(smoothstep(0.0, 0.12, from_edge), 0.04);
    let share = bent / max(through, 1e-4);
    pbr_input.material.thickness = bent;
    pbr_input.material.attenuation_distance = max(pbr_input.material.attenuation_distance * share, 1e-5);
}

    // Foam. Where the water meets something: within 10 cm of it, or less
    // where the water itself is a film thinner than that.
    var edge = 1.0 - smoothstep(0.0, min(0.1, 0.4 * column), deep);
    // On a beach the wash is the foam; this would whiten all the shallows.
    if column < DEEP && !fills {
        edge *= smoothstep(0.05, 0.4, column);
    }
    // in streaks on a current, drawn out along it:
    let downstream = run / max(speed, 1e-3);
    let carried_at = position.xz - run * time;
    let along = vec2<f32>(
        dot(carried_at, downstream) * 0.09,
        dot(carried_at, vec2<f32>(-downstream.y, downstream.x)) * 0.55,
    );
    var streaks = 0.0;
    if !fills {
        let carried = textureSample(ripple_texture, ripple_sampler, along).z;
        streaks = smoothstep(0.7, 0.85, carried) * clamp(speed / 0.6, 0.0, 1.0) * 0.45;
    }
    // on a crest that is about to break, where the swell draws the surface
    // together. Only the sharpest crests break: a sea is not white all over.
    let breaking = smoothstep(0.33, 0.52, sea.squeeze + gust);
    // where a wave is as high as the water under it is deep:
    var surf = 0.0;
    // and where the water runs out over a shore. As a wave comes in, its
    // edge is a line of new foam; as it goes out, it leaves lace behind
    // that thins until the next one.
    var wash_new = 0.0;
    var wash_left = 0.0;
    if column < DEEP && !fills {
        surf = smoothstep(0.25, 0.7, sea.by.y / max(bed_depth, 0.1)) * (1.0 - smoothstep(1.0, 2.5, bed_depth));
        let coming = smoothstep(-0.12, 0.22, sea.rate);
        wash_new = (1.0 - smoothstep(0.0, 0.06, column)) * (0.6 + 0.4 * coming);
        wash_left = pow(1.0 - smoothstep(0.0, 0.42, column), 2.0) * (0.32 + 0.26 * coming);
    }
    // Where water that fills runs fast or falls. A film of it over a floor
    // is too thin to foam.
    var rush = 0.0;
    if fills {
        rush = (smoothstep(1.2, 2.8, speed) * 0.8 + smoothstep(0.5, 1.2, length(sea.slope)) * 0.8)
            * smoothstep(0.03, 0.15, column);
    }
    // What has just been made, and what is left of what was made before
    // (behind a crest, behind a boat, on a current, up a beach).
    let setting = clamp(water.look.x * 2.0, 0.0, 1.0);
    let made = clamp(edge * 0.8 + breaking + surf + wash_new + rush + max(stirred.z - 0.45, 0.0) * 1.5, 0.0, 1.0) * setting;
    let left = clamp(streaks + trail * 0.8 + wash_left + stirred.z * 0.7, 0.0, 1.0) * setting;
    // The water carries its foam. Water that fills runs a different way in
    // every cell, which would tear the pattern: there it stays where it is.
    var carried_by = run * time * 0.6;
    if fills {
        carried_by = vec2<f32>(0.0);
    }
    let froth = foam_at(rest - carried_by, made, left, slope, time);
    let foam = froth.cover;

    // Water is not only a filter. What is in it scatters light back: the
    // more water in the way, the less of the bed shows (the material's own
    // absorption, with the real depth) and the more of the water's own
    // colour, lit like any matt surface: a muddy flood is brown in the sun,
    // darker in the shade, and not black.
    var clear = exp(-through / water.body.a);
    var lit_input = pbr_input;
    lit_input.N = vec3<f32>(0.0, 1.0, 0.0);
    lit_input.material.base_color = vec4<f32>(1.0);
    lit_input.material.specular_transmission = 0.0;
    lit_input.material.perceptual_roughness = 1.0;
    lit_input.material.reflectance = vec3<f32>(0.0);
    lit_input.material.thickness = 0.0;
    lit_input.specular_occlusion = 0.0;
    // The light a white, matt, level thing would send back from here.
    let lit = apply_pbr_lighting(lit_input).rgb;
    // Less than a solid surface of the water's colour would send back: the
    // light goes in before it comes out.
    var body = lit * water.body.rgb * 0.6 * (1.0 - clear) * (1.0 - foam);

    var sun = vec3<f32>(0.0, 1.0, 0.0);
    if lights.n_directional_lights > 0u {
        sun = lights.directional_lights[0].direction_to_light;
    }
    // Light comes through a crest that stands between the eye and a low
    // sun: the top of the wave glows in the water's own colour, brighter.
    if water.sheet.w > 0.0 {
        let lifted = clamp(sea.by.y / (0.5 * water.sheet.w), 0.0, 1.0);
        let against = pow(clamp(dot(-normalize(towards_eye.xz), normalize(sun.xz + vec2<f32>(1e-4))), 0.0, 1.0), 3.0);
        let low = 1.0 - clamp(sun.y, 0.0, 1.0);
        body += lit * (water.body.rgb * 2.5 + vec3<f32>(0.0, 0.05, 0.04)) * lifted * lifted * against * low * (1.0 - foam);
    }

    // The sun through the ripples draws bright lines on a shallow bed.
    var caustics = vec3<f32>(0.0);
@if(DEPTH_PREPASS) {
    if is_front && sun.y > 0.05 {
        let on_bed = position - towards_eye * through;
        // Where the light that lands there came through the surface.
        let came_through = on_bed.xz + sun.xz / sun.y * deep;
        let one = textureSample(ripple_texture, ripple_sampler, came_through * 0.31 + vec2<f32>(time * 0.021, time * 0.013)).z;
        let other = textureSample(ripple_texture, ripple_sampler, came_through * 0.37 - vec2<f32>(time * 0.017, -time * 0.019)).z;
        let lines = pow(clamp(1.0 - abs(one - other) * 5.0, 0.0, 1.0), 5.0);
        // They need some water to gather in, and are lost in a lot of it.
        let gathered = smoothstep(0.03, 0.4, deep) * (1.0 - smoothstep(2.0, 6.0, deep));
        caustics = lit * lines * gathered * clear * (1.0 - foam) * 0.55;
    }
}

    // From under the water the surface is a window straight up and a
    // mirror of the deep everywhere else.
    var window = 1.0;
    if !is_front {
        normal = -normal;
        let up_through = abs(dot(normal, towards_eye));
        window = smoothstep(0.6, 0.72, up_through);
        clear = 1.0;
        body = lit * water.body.rgb * 0.6 * (1.0 - window);
    }

    // Foam is matt, lumpy and white where it is thick. Lace is a film: the
    // water's colour is in it, and a little of what is under it shows.
    let thin = clamp(water.body.rgb * 1.6 + vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0));
    let froth_colour = mix(thin, vec3<f32>(1.0), froth.thick) * froth.shade;
    pbr_input.N = normalize(normal + vec3<f32>(froth.bump.x, 0.0, froth.bump.y));
    pbr_input.material.base_color = vec4<f32>(mix(vec3<f32>(1.0), froth_colour, foam), 1.0);
    pbr_input.material.specular_transmission *= (1.0 - foam * (0.7 + 0.3 * froth.thick)) * window;
    pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, 0.92, foam);

    // The mirror picture, drawn left for right (mirror.rs). Ripples push it
    // about, less with distance, as they do a real reflection.
    var mirrored = vec4<f32>(0.0);
    if water.look.z > 0.5 && is_front {
        var at = (in.position.xy - view.viewport.xy) / view.viewport.zw;
        at.x = 1.0 - at.x;
        // The swell tilts the picture as the ripples do, by no more than a
        // steep ripple would.
        let tilt = slope + clamp(sea.slope, vec2<f32>(-0.3), vec2<f32>(0.3));
        at += vec2<f32>(tilt.x, -tilt.y) * water.look.w / (1.0 + distance * 0.04);
        mirrored = textureSampleLevel(mirror_texture, ripple_sampler, clamp(at, vec2<f32>(0.002), vec2<f32>(0.998)), 0.0);
        // With the sky drawn in it (look.z 2), the picture is whole: the sky
        // is drawn with no coverage, but it is there.
        if water.look.z > 1.5 {
            mirrored.a = 1.0;
        }
        mirrored.a = clamp(mirrored.a, 0.0, 1.0) * (1.0 - foam);
    }
    // Where the mirror has the scene, the sky's light is not also reflected.
    pbr_input.specular_occlusion = pbr_input.specular_occlusion * (1.0 - mirrored.a);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);

    // Water reflects 2% head on and everything at a glance.
    let facing = clamp(dot(normal, towards_eye), 0.0, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - facing, 5.0);
    // Light goes into foam and comes out all over it: it is brighter than
    // a matt white surface turned from the sun would be.
    let glow = lit * foam * froth.thick * 0.3;
    out.color = vec4<f32>(out.color.rgb + body + caustics + glow + mirrored.rgb * mirrored.a * fresnel, out.color.a);

    out.color = main_pass_post_lighting_processing(pbr_input, out.color);

    // The water has no edge to it. Where it runs out over ground, the last
    // few centimetres of it give way to the ground as it is drawn without
    // water (the picture Bevy keeps for seeing through things), so there is
    // no line where the sheet meets the sand, and none where it meets a
    // wall. The band is wider far off, where a few centimetres are less
    // than a pixel.
@if(DEPTH_PREPASS) {
    if is_front {
        let there = smoothstep(0.0, SOFT_EDGE + distance * 0.0015, deep);
        let dry = textureSampleLevel(
            view_transmission_texture,
            view_transmission_sampler,
            in.position.xy / vec2<f32>(textureDimensions(view_transmission_texture)),
            0.0,
        );
        out.color = vec4<f32>(mix(dry.rgb, out.color.rgb, there), out.color.a);
    }
}
    return out;
}
