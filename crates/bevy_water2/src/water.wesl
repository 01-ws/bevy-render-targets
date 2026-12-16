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
    mesh_view_bindings::{view, globals, lights},
    view_transformations::{position_world_to_clip, position_world_to_view, depth_ndc_to_view_z},
};
import bevy_pbr::render::mesh_bindings::mesh;
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

@if(DEPTH_PREPASS)
import bevy_pbr::prepass::utils::prepass_depth;
// What is behind the water, drawn without it: only a view with screen-space
// transmission has it.
@if(VIEW_TRANSMISSION_TEXTURE)
import bevy_pbr::render::mesh_view_bindings::{view_transmission_texture, view_transmission_sampler};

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
    /// x: how much of the mirror picture shows, 0 to 1. y: how much foam
    /// where the water meets something. z: how far under the surface that
    /// foam starts, in metres. w: how much foam a shore's waves leave.
    tune: vec4<f32>,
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
    /// z: cells a metre. w: how fast the water's clock runs (its pace).
    grid: vec4<f32>,
    /// rgb: the colour of its foam. a: how much it reflects head on.
    froth: vec4<f32>,
    /// rgb: the colour of its light where it has no temperature. a: how
    /// bright that light is where it is hottest, in nits; 0 is no glow.
    glow: vec4<f32>,
    /// What floats on it (liquid.rs). rgb: its colour. a: how much of the
    /// surface it covers, 0 to 1.
    crust: vec4<f32>,
    /// x: its temperature, in kelvin (0: its light is glow's colour).
    /// y: how thick it is, 0 to 1. z: how wide a plate of its crust is, m.
    /// w: how much hot air over it wavers it, 0 to 1.
    liquid: vec4<f32>,
    /// x: how many bubbles, 0 to 1. y: how wide one grows, m. z: how wide
    /// an island of slag is, m.
    bubbles: vec4<f32>,
    /// rgb: the colour of its shallows.
    shallow: vec4<f32>,
    /// x: its sheen, 0 to 1. y: its silt, 0 to 1. z: how wide its rim is,
    /// m. w: how much of a metal it is, 0 to 1.
    film: vec4<f32>,
    /// rgb: the colour of its rim.
    rim: vec4<f32>,
    /// rgb: the colour of its slag. a: how much of the surface it covers.
    slag: vec4<f32>,
    /// x: its form (0 ripples, 1 lumps, 2 swells, 3 folds, 4 ropes, 5 still).
    /// y: how high it stands, m. z: how wide a feature is, m. w: how fast it
    /// changes.
    form: vec4<f32>,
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

// Where Bevy draws the material bindless (BINDLESS), its settings are in an
// array and its textures and sampler in Bevy's binding arrays, found
// through the material's slot as Bevy finds StandardMaterial's
// (pbr_bindings.wesl), so they do not count against a shader stage's
// directly bound samplers (16 on Apple's GPUs); elsewhere they are bound as
// they are. The settings are read once at the start of each entry point
// into `water` (`bind_water`), so the rest of the shader reads them either
// way; the textures are read through the functions below.
@if(BINDLESS) {
// A material's entries in the bindless index table: its bindless indices
// 100 to 105 (lib.rs, `WaterSurface`).
struct WaterIndices {
    water: u32,          // 100
    ripple_texture: u32, // 101
    ripple_sampler: u32, // 102
    mirror_texture: u32, // 103
    ground_texture: u32, // 104
    foam_texture: u32,   // 105
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<storage> water_indices: array<WaterIndices>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage> water_array: array<WaterUniform>;
var<private> water: WaterUniform;
var<private> water_slot: u32;
}
@else {
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> water: WaterUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var ripple_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var ripple_sampler: sampler;
// Read with the ripples' sampler (lib.rs).
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var mirror_texture: texture_2d<f32>;
// The bed's height, or water that fills, as the bytes of 32-bit floats.
// Read texel by texel (`grid_cell`).
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var ground_texture: texture_2d<f32>;
// What foam is drawn with (foam.rs): its lace in red, its body in green,
// its patches in blue. Read with the ripples' sampler.
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var foam_texture: texture_2d<f32>;
}

/// Reads the settings of the material that draws the mesh instance
/// `instance_index`, where it is bindless; nothing to do elsewhere. Called
/// first in each entry point.
fn bind_water(instance_index: u32) {
@if(BINDLESS) {
    water_slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    water = water_array[water_indices[water_slot].water];
}
}

/// The ripple texture at `uv`, with the ripples' sampler.
fn ripples(uv: vec2<f32>) -> vec4<f32> {
@if(BINDLESS) {
    let indices = water_indices[water_slot];
    return textureSample(
        bindless_textures_2d[indices.ripple_texture],
        bindless_samplers_filtering[indices.ripple_sampler],
        uv,
    );
}
@else {
    return textureSample(ripple_texture, ripple_sampler, uv);
}
}

/// The foam texture at `uv`, with the ripples' sampler.
fn foam_texel(uv: vec2<f32>) -> vec4<f32> {
@if(BINDLESS) {
    let indices = water_indices[water_slot];
    return textureSample(
        bindless_textures_2d[indices.foam_texture],
        bindless_samplers_filtering[indices.ripple_sampler],
        uv,
    );
}
@else {
    return textureSample(foam_texture, ripple_sampler, uv);
}
}

/// The mirror picture at `uv`, its top level, with the ripples' sampler.
fn mirror_texel(uv: vec2<f32>) -> vec4<f32> {
@if(BINDLESS) {
    let indices = water_indices[water_slot];
    return textureSampleLevel(
        bindless_textures_2d[indices.mirror_texture],
        bindless_samplers_filtering[indices.ripple_sampler],
        uv,
        0.0,
    );
}
@else {
    return textureSampleLevel(mirror_texture, ripple_sampler, uv, 0.0);
}
}

/// A texel of the ground texture, as it is.
fn ground_texel(at: vec2<i32>) -> vec4<f32> {
@if(BINDLESS) {
    return textureLoad(bindless_textures_2d[water_indices[water_slot].ground_texture], at, 0);
}
@else {
    return textureLoad(ground_texture, at, 0);
}
}

/// The ground texture's size, in texels.
fn ground_texels() -> vec2<i32> {
@if(BINDLESS) {
    return vec2<i32>(textureDimensions(bindless_textures_2d[water_indices[water_slot].ground_texture]));
}
@else {
    return vec2<i32>(textureDimensions(ground_texture));
}
}

/// The 32-bit float whose four bytes an eight-bit texel holds (bed.rs,
/// fill.rs: the grid's floats as the bytes of `Rgba8Unorm` texels, so that
/// it is a texture any binding array takes). Exact.
fn float_of(texel: vec4<f32>) -> f32 {
    let bytes = vec4<u32>(round(texel * 255.0));
    return bitcast<f32>(bytes.x | (bytes.y << 8u) | (bytes.z << 16u) | (bytes.w << 24u));
}

/// The grid's size in cells: a bed's cell is one texel (one float), a
/// filling's four (four floats).
fn grid_cells() -> vec2<i32> {
    let texels = ground_texels();
    if water.sheet.z > 1.5 {
        return vec2<i32>(texels.x / 4, texels.y);
    }
    return texels;
}

/// A cell of the grid (in range): a bed's height in x (as an `R32Float`
/// texel read: y and z 0, w 1), or a filling's four values.
fn grid_cell(cell: vec2<i32>) -> vec4<f32> {
    if water.sheet.z > 1.5 {
        let x = cell.x * 4;
        return vec4<f32>(
            float_of(ground_texel(vec2<i32>(x, cell.y))),
            float_of(ground_texel(vec2<i32>(x + 1, cell.y))),
            float_of(ground_texel(vec2<i32>(x + 2, cell.y))),
            float_of(ground_texel(vec2<i32>(x + 3, cell.y))),
        );
    }
    return vec4<f32>(float_of(ground_texel(cell)), 0.0, 0.0, 1.0);
}

/// The ground texture between the middles of the four cells about `grid`
/// (in cells, from the grid's corner), as bed.rs reads its bed.
fn ground_between(grid: vec2<f32>) -> vec4<f32> {
    let most = grid_cells() - vec2<i32>(1);
    let start = grid - 0.5;
    let low = floor(start);
    let share = start - low;
    let cell = vec2<i32>(low);
    let a = grid_cell(clamp(cell, vec2<i32>(0), most));
    let b = grid_cell(clamp(cell + vec2<i32>(1, 0), vec2<i32>(0), most));
    let c = grid_cell(clamp(cell + vec2<i32>(0, 1), vec2<i32>(0), most));
    let d = grid_cell(clamp(cell + vec2<i32>(1, 1), vec2<i32>(0), most));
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
    bind_water(vertex_in.instance_index);
    var out: VertexOutput;
    let vertex = decompress_vertex(vertex_in, vertex_in.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_in.instance_index);
    let rest = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    var place = rest.xyz;
    var normal = vec3<f32>(0.0, 1.0, 0.0);

    if water.sheet.z > 1.5 {
        // Water that fills: this point is the middle of a cell, and the
        // cell says how high the water stands.
        let cells = grid_cells();
        let most = cells - vec2<i32>(1);
        let cell = clamp(vec2<i32>(vertex.uv * vec2<f32>(cells)), vec2<i32>(0), most);
        place.y = grid_cell(cell).x;
        let east = grid_cell(min(cell + vec2<i32>(1, 0), most)).x;
        let west = grid_cell(max(cell - vec2<i32>(1, 0), vec2<i32>(0))).x;
        let south = grid_cell(min(cell + vec2<i32>(0, 1), most)).x;
        let north = grid_cell(max(cell - vec2<i32>(0, 1), vec2<i32>(0))).x;
        // A fall is steep, and the edge of the water steeper: neither is
        // taken for more than it is worth.
        let slope = clamp(vec2<f32>(east - west, south - north) * 0.5 * water.grid.z, vec2<f32>(-1.5), vec2<f32>(1.5));
        normal = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    } else if all(abs(vertex.position.xz) <= water.sheet.xy + vec2<f32>(0.01)) {
        // Within the sheet. Past it is the skirt of an endless sheet,
        // which stays level.
        let moved = swell(rest.xz, globals.time * water.grid.w, CARRIED, depth_at(rest.xz, rest.y));
        place += moved.by;
        normal = normalize(vec3<f32>(-moved.slope.x, 1.0 - moved.squeeze, -moved.slope.y));
        // A liquid's own form (mud's lumps, lava's ropes) stands on it.
        if water.form.x > 0.5 {
            let time = globals.time * water.grid.w;
            place.y += form_height(rest.xz, time);
            let rise = form_slope(rest.xz, time);
            normal = normalize(normal + vec3<f32>(-rise.x, 0.0, -rise.y));
        }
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

/// Smooth noise, -1 to 1, about features a unit apart.
fn smooth_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = hash(cell);
    let b = hash(cell + vec2<f32>(1.0, 0.0));
    let c = hash(cell + vec2<f32>(0.0, 1.0));
    let d = hash(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y) * 2.0 - 1.0;
}

/// Soft lumps about scattered points, each breathing slowly: 0 between
/// them to about 1 on one.
fn lumps(p: vec2<f32>, time: f32) -> f32 {
    let cell = floor(p);
    var sum = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let at = cell + vec2<f32>(f32(x), f32(y));
            let seed = hash(at + 0.71);
            let middle = at + vec2<f32>(hash(at + 3.1), hash(at + 5.9)) * 0.7 + 0.15;
            let to = p - middle;
            let radius = 0.22 + 0.2 * seed;
            let swell = 0.75 + 0.25 * sin(time * (0.05 + 0.05 * seed) + seed * 6.2832);
            sum += exp(-dot(to, to) / (radius * radius)) * swell;
        }
    }
    return sum;
}

/// The height of the liquid's form at `at` (metres, world X and Z) over its
/// level, in metres, `time` seconds in on the water's clock. 0 for ripples.
fn form_height(at: vec2<f32>, time: f32) -> f32 {
    let kind = water.form.x;
    if kind < 0.5 {
        return 0.0;
    }
    let size = water.form.z;
    let slow = time * water.form.w;
    // The flow carries the form along.
    let carried = (at - water.flow.xy * time) / size;
    var height = 0.0;
    if kind < 1.5 {
        // Lumps: blobs on blobs, all but still, settling slowly.
        height = (lumps(carried + vec2<f32>(slow * 0.004, 0.0), slow) * 0.7
            + lumps(carried * 2.13 + vec2<f32>(5.3, 1.7), slow * 1.3) * 0.3) * 0.9 - 0.55;
    } else if kind < 2.5 {
        // Swells: broad, smooth and heavy.
        height = smooth_noise(carried * 0.8 + vec2<f32>(slow * 0.03, slow * 0.02)) * 0.75
            + smooth_noise(carried * 1.7 - vec2<f32>(slow * 0.04, -slow * 0.025)) * 0.25;
    } else if kind < 3.5 {
        // Folds: the surface warped about itself, as the flow turns it,
        // with ridges where it is pushed together.
        let warp = vec2<f32>(
            smooth_noise(carried * 0.6 + vec2<f32>(slow * 0.05, 0.0)),
            smooth_noise(carried * 0.6 + vec2<f32>(7.1, -slow * 0.05)),
        );
        let folded = carried + warp * 0.9;
        let ridge = 1.0 - abs(smooth_noise(folded * 1.1));
        height = (ridge * ridge - 0.45) * 1.3 + smooth_noise(folded * 2.6) * 0.2;
    } else if kind < 4.5 {
        // Ropes: folds across the flow, bowed downstream and bent, over
        // broad upwellings where the melt rises.
        let along = select(vec2<f32>(1.0, 0.0), normalize(water.flow.xy), length(water.flow.xy) > 1e-4);
        let u = dot(carried, along);
        let v = dot(carried, vec2<f32>(-along.y, along.x));
        let bent = u * 2.2 + 0.45 * sin(v * 1.3) + smooth_noise(carried * 0.45 + vec2<f32>(slow * 0.02)) * 1.2;
        let rope = 0.5 + 0.5 * cos(bent * 6.2832);
        let welling = smooth_noise(carried * 0.3 + vec2<f32>(0.0, slow * 0.03));
        height = (rope * rope - 0.35) * 0.5 + welling * 0.75;
    } else {
        // Still: a little slow motion.
        height = smooth_noise(carried + vec2<f32>(slow * 0.02, 0.0)) * 0.6
            + smooth_noise(carried * 2.3 - vec2<f32>(0.0, slow * 0.03)) * 0.3;
    }
    height *= water.form.y * 0.5;
    // Where something went through it, it was pushed aside into a bank, and
    // closes up again.
    if water.bubbles.w > 0.0 {
        let trail = trail_at(at);
        height += (trail.y * 0.45 - trail.x) * max(water.form.y, 0.06) * 0.8;
    }
    return height;
}


/// Where things have moved through the liquid lately (rings.rs: each ring
/// is where a thing was), for a liquid that holds a trail. x: how much the
/// liquid there was pushed aside, 0 to 1, less as it closes up. y: the bank
/// pushed up beside the way it went.
fn trail_at(at: vec2<f32>) -> vec2<f32> {
    let hold = water.bubbles.w;
    let width = water.shallow.w;
    var trail = vec2<f32>(0.0);
    if hold <= 0.0 || width <= 0.0 {
        return trail;
    }
    let radius = width * 0.6;
    for (var index = 0; index < RINGS; index = index + 1) {
        let ring = water.rings[index];
        if ring.w <= 0.0 {
            continue;
        }
        var age = globals.time - ring.z;
        if age < 0.0 {
            age += CLOCK_TURNS;
        }
        if age > hold {
            continue;
        }
        let x = length(at - ring.xy) / radius;
        let share = 1.0 - age / hold;
        let left = share * share * (3.0 - 2.0 * share);
        // Anything that moves through it at all pushes it aside its whole width.
        let strong = clamp(ring.w * 4.0, 0.6, 1.0);
        trail.x = max(trail.x, exp(-x * x * 1.6) * left * strong);
        trail.y = max(trail.y, exp(-(x - 1.25) * (x - 1.25) * 5.0) * left * strong);
    }
    trail.y *= 1.0 - trail.x;
    return trail;
}

/// The slope of the liquid's form at `at`: how it rises along X and Z.
fn form_slope(at: vec2<f32>, time: f32) -> vec2<f32> {
    let delta = water.form.z * 0.04;
    let here = form_height(at, time);
    return vec2<f32>(form_height(at + vec2<f32>(delta, 0.0), time) - here, form_height(at + vec2<f32>(0.0, delta), time) - here) / delta;
}

/// How a height that is known per pixel rises along world X and Z, from how
/// it and the place change across the pixel.
fn world_gradient(height: f32, at: vec2<f32>) -> vec2<f32> {
    let across = dpdx(at);
    let down = dpdy(at);
    let height_across = dpdx(height);
    let height_down = dpdy(height);
    let det = across.x * down.y - across.y * down.x;
    if abs(det) < 1e-12 {
        return vec2<f32>(0.0);
    }
    let gradient = vec2<f32>(height_across * down.y - height_down * across.y, height_down * across.x - height_across * down.x) / det;
    // A step within a pixel is a bevel, not a cliff.
    let steep = length(gradient);
    return gradient * min(steep, 1.2) / max(steep, 1e-5);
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
    let one = foam_texel(first_at);
    let two = foam_texel(second_at);
    // Foam lies in rags: there is more of it here and less there.
    let blotch = foam_texel(at * 0.047 + vec2<f32>(0.0, time * 0.002)).b;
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
    return ripples(at).xy * 2.0 - 1.0;
}

/// Where in its cell (0 to 1 each way) the middle of the plate of `cell` is.
fn plate_middle(cell: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(hash(cell + 3.17), hash(cell + 7.71)) * 0.76 + 0.12;
}

/// The plates of a crust, as cells about scattered points (`at` in plates).
/// x: how far `at` is inside its plate, from the nearest border with
/// another, in plates. y: which plate it is, 0 to 1. z: how far it is from
/// its plate's middle.
fn plates(at: vec2<f32>) -> vec3<f32> {
    let cell = floor(at);
    let inside = at - cell;
    var to_nearest = vec2<f32>(0.0);
    var nearest = vec2<f32>(0.0);
    var best = 8.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let offset = vec2<f32>(f32(x), f32(y));
            let to = offset + plate_middle(cell + offset) - inside;
            let apart = dot(to, to);
            if apart < best {
                best = apart;
                to_nearest = to;
                nearest = offset;
            }
        }
    }
    // The border: halfway to each neighbour's middle, along the line to it.
    var border = 8.0;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            let offset = nearest + vec2<f32>(f32(x), f32(y));
            let to = offset + plate_middle(cell + offset) - inside;
            let between = to - to_nearest;
            if dot(between, between) > 1e-5 {
                border = min(border, dot(0.5 * (to_nearest + to), normalize(between)));
            }
        }
    }
    return vec3<f32>(border, hash(cell + nearest + 0.5), sqrt(best));
}

/// What floats on the liquid at a place.
struct Crust {
    /// How much of the pixel it covers, 0 to 1.
    cover: f32,
    /// How hot what shows there is, 0 to 1: the middle of a crack is
    /// hottest, a plate's edge still warm.
    heat: f32,
    /// How light this plate is against the others.
    shade: f32,
    /// How the plate tilts the surface, and its own roughness.
    bump: vec2<f32>,
    /// How high the plate stands, 0 in a crack to 1 a little way in from
    /// its edge: its edges are bevelled.
    height: f32,
}

/// The crust at `at` (metres, in the liquid that carries it), where `cover`
/// is how much of the surface it covers and `size` how wide a plate is.
fn crust_at(at: vec2<f32>, cover: f32, size: f32) -> Crust {
    var crust: Crust;
    var plate_at = at / size;
    // Plates are not polygons: their outlines are pulled about.
    let warp = ripples(plate_at * 0.21).xy * 2.0 - 1.0;
    plate_at += warp * 0.22;
    let plate = plates(plate_at);
    // Some plates are larger than others, the more so where there are few
    // (rafts of scum); the crack is half on each side.
    let share = clamp(cover + (plate.y - 0.5) * (0.15 + 0.6 * (1.0 - cover)), 0.0, 1.0);
    let half_crack = (1.0 - share) * 0.45 + 0.004;
    // Its edge is ragged, and the rag is torn finer still.
    let rag = (foam_texel(at * 0.9 / size).g - 0.5) * 0.09
        + (foam_texel(at * 3.1 / size).r - 0.5) * 0.04;
    let into = plate.x - half_crack + rag * (0.4 + share);
    let blur = max(fwidth(plate.x) * 0.75, 0.002);
    crust.cover = smoothstep(-blur, blur, into);
    crust.height = smoothstep(-blur, 0.06 + blur, into);
    // The middle of a crack is hottest; the crust's edge is still red for
    // a few centimetres in.
    let across = clamp(plate.x / max(half_crack, 1e-3), 0.0, 1.0);
    let in_crack = (1.0 - crust.cover) * (1.0 - 0.5 * across * across);
    let edge = crust.cover * exp(-max(into, 0.0) * size / 0.03) * 0.6;
    crust.heat = max(in_crack, edge);
    // A crust that is nearly whole is cracked finer across its plates too:
    // thin seams, a little warm.
    // (Read everywhere: what a pixel's neighbours read is how wide a seam is.)
    let whole = smoothstep(0.55, 0.85, share);
    let fine = plates(plate_at * 2.7 + vec2<f32>(17.3, 5.1));
    let fine_blur = max(fwidth(fine.x) * 0.75, 0.002);
    let width = 0.035 * (0.5 + fine.y);
    let seam = (1.0 - smoothstep(width - fine_blur, width + fine_blur, fine.x + rag * 0.3)) * whole * crust.cover;
    crust.cover *= 1.0 - seam * 0.8;
    crust.heat = max(crust.heat, seam * 0.62);
    crust.shade = 0.7 + 0.6 * hash(vec2<f32>(plate.y * 91.7, 3.3));
    // Each plate tilts its own way, and is rough on its face.
    let tilt = vec2<f32>(hash(vec2<f32>(plate.y * 17.3, 1.1)), hash(vec2<f32>(plate.y * 29.9, 2.2))) - 0.5;
    let grain = ripples(at * 1.7 / size + vec2<f32>(plate.y * 5.0)).xy * 2.0 - 1.0;
    crust.bump = (tilt * 0.12 + grain * 0.18) * crust.cover;
    return crust;
}

/// Bubbles at a place.
struct Bubbles {
    /// How they tilt the surface: the domes, and the rings they leave.
    slope: vec2<f32>,
    /// How much of the pixel a dome covers, 0 to 1, and its rim brighter.
    dome: f32,
    /// A ring of froth, where one has just burst.
    burst: f32,
    /// Where one has just burst: the crust is broken and the liquid under
    /// it shows.
    hole: f32,
}

/// The bubbles at `at` (metres), `many` 0 to 1 of them, each growing to
/// `size` across and bursting, slower the thicker the liquid.
fn bubbles_at(at: vec2<f32>, time: f32, many: f32, size: f32, thick: f32) -> Bubbles {
    var bubbles: Bubbles;
    bubbles.slope = vec2<f32>(0.0);
    bubbles.dome = 0.0;
    bubbles.burst = 0.0;
    bubbles.hole = 0.0;
    for (var layer = 0; layer < 2; layer = layer + 1) {
        // A bubble at a time to a cell, four times as wide as a bubble.
        let cell_size = size * (4.0 + 1.3 * f32(layer));
        let scaled = at / cell_size + vec2<f32>(f32(layer) * 0.37, f32(layer) * 0.71);
        let cell = floor(scaled);
        let seed = hash(cell + f32(layer) * 5.3);
        // Its life: it rises and swells for most of it, then bursts.
        let life = (2.5 + 3.0 * seed) * (1.0 + 2.0 * thick);
        let clock = time / life + seed * 13.0;
        let turn = floor(clock);
        let age = fract(clock);
        // Only some cells have one in a turn.
        if hash(cell + vec2<f32>(turn * 1.71, f32(layer))) > many {
            continue;
        }
        let middle = vec2<f32>(hash(cell + turn + 0.31), hash(cell + turn + 0.93)) * 0.4 + 0.3;
        let to = (fract(scaled) - middle) * cell_size;
        let distance = length(to);
        let out = to / max(distance, 1e-4);
        let radius = size * 0.5 * (0.6 + 0.8 * hash(cell + turn + 4.4));
        const SWELLS: f32 = 0.82;
        if age < SWELLS {
            // A dome, growing: a sphere's cap, steep at its rim.
            let grown = smoothstep(0.0, SWELLS, age);
            let reach = radius * (0.2 + 0.8 * grown);
            let x = distance / reach;
            if x < 1.0 {
                let rise = sqrt(max(1.0 - x * x, 0.0));
                bubbles.slope += out * min(x / max(rise, 0.2), 3.0) * (0.25 + 0.5 * grown);
                bubbles.dome = max(bubbles.dome, (1.0 - smoothstep(0.85, 1.0, x)) * (0.3 + 0.7 * grown) * (0.6 + 0.4 * x * x));
            }
        } else {
            // It has burst: a ring runs out from where it was, and froth.
            let since = (age - SWELLS) / (1.0 - SWELLS);
            let front = radius * (0.6 + 1.6 * since);
            let behind = distance - front;
            let width = radius * 0.35;
            let left = 1.0 - since;
            bubbles.slope += out * sin(behind * 6.2832 / (radius * 0.7)) * exp(-behind * behind / (width * width)) * left * 0.6;
            bubbles.burst = max(bubbles.burst, exp(-behind * behind / (width * width * 0.5)) * left);
            bubbles.hole = max(bubbles.hole, (1.0 - smoothstep(front * 0.7, front, distance)) * left * left);
        }
    }
    return bubbles;
}

/// The colour of a body glowing at `kelvin`, linear, with red 1 (Tanner
/// Helland's fit, as the fire's flames and liquid.rs have it).
fn blackbody(kelvin: f32) -> vec3<f32> {
    let k = kelvin / 100.0;
    let green = clamp((99.4708 * log(k) - 161.1196) / 255.0, 0.0, 1.0);
    let blue = clamp((138.5177 * log(max(k - 10.0, 1.0)) - 305.0448) / 255.0, 0.0, 1.0);
    return pow(vec3<f32>(1.0, green, blue), vec3<f32>(2.2));
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    bind_water(in.instance_index);
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let position = in.world_position.xyz;
    // The water's own clock: the swell, the ripples and the foam's drift at its pace. Rings\n    // keep the real one, which their start times are on.
    let time = globals.time * water.grid.w;
    let per_metre = 1.0 / water.flow.z;
    let fills = water.sheet.z > 1.5;
    // How thick the liquid is (liquid.rs): the finer ripples die in it.
    let thick = water.liquid.y;
    let thin = 1.0 - thick;
    // How rough its surface is between the ripples, as its material has it.
    let roughness = pbr_input.material.perceptual_roughness;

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
    let gust = (foam_texel(position.xz * 0.011 + vec2<f32>(time * 0.0015, 0.0)).b - 0.5) * 0.14
        + (foam_texel(position.xz * 0.13 + vec2<f32>(0.0, time * 0.004)).g - 0.5) * 0.11;
    // Which way and how fast the water runs here, and how much of it
    // stands over the ground (DEEP where that is not known).
    var run = water.flow.xy;
    var column = DEEP;
    var bed_depth = DEEP;
    var trail = 0.0;
    if fills {
        // Water that fills: its cells say.
        let filled = ground_between(in.uv * vec2<f32>(grid_cells()));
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
        slope = (ripple_slope(long_at) + ripple_slope(short_at) * 0.6 * thin * thin) * water.flow.w;
    }
    if water.look.y > 0.0 {
        // Rings blur into chop at a distance.
        slope += rain_rings(position.xz, time) * water.look.y * thin / (1.0 + distance * 0.08);
    }
    // A liquid with a form of its own has little of water's ripples: the
    // form is its surface.
    var form_here = 0.0;
    var form_tilt = vec2<f32>(0.0);
    if water.form.x > 0.5 {
        slope *= select(0.3, 0.08, water.form.x < 1.5);
        form_here = form_height(rest, time) / max(water.form.y * 0.5, 1e-4);
        form_tilt = form_slope(rest, time);
    }
    // What has moved through the water, or fallen into it.
    let stirred = rings_at(position.xz, globals.time);
    // And the trail it leaves in a liquid that holds one.
    var wake = vec2<f32>(0.0);
    if water.bubbles.w > 0.0 {
        wake = trail_at(position.xz);
    }
    slope += stirred.xy * (1.0 - 0.7 * thick);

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

    // What the liquid does on its own, and what floats on it (liquid.rs).
    // Hot air over it wavers what is seen of it: the crust and its cracks
    // swim a little, on the real clock (it is the air that moves).
    var wobble = vec2<f32>(0.0);
    if water.liquid.w > 0.0 {
        let air = ripple_slope(position.xz * 0.6 + vec2<f32>(globals.time * 0.37, -globals.time * 0.53))
            + ripple_slope(position.xz * 1.7 - vec2<f32>(globals.time * 0.71, globals.time * 0.29)) * 0.5;
        wobble = air * water.liquid.w * 0.035 / (1.0 + distance * 0.03);
        slope += air * water.liquid.w * 0.01;
    }
    // Bubbles rise, swell and burst.
    var bubbles: Bubbles;
    bubbles.slope = vec2<f32>(0.0);
    bubbles.dome = 0.0;
    bubbles.burst = 0.0;
    bubbles.hole = 0.0;
    if water.bubbles.x > 0.0 {
        bubbles = bubbles_at(rest - run * time * 0.5, time, water.bubbles.x, water.bubbles.y, thick);
        // A small bubble far off is less than a pixel.
        let seen = 1.0 - smoothstep(60.0, 400.0, distance / water.bubbles.y);
        bubbles.slope *= seen;
        bubbles.dome *= seen;
        bubbles.burst *= seen;
        slope += bubbles.slope;
    }
    // The crust: plates that drift with the flow and wander a little on
    // their own, with the liquid in the cracks between them.
    var crust: Crust;
    crust.cover = 0.0;
    crust.heat = 1.0;
    crust.shade = 1.0;
    crust.height = 0.0;
    crust.bump = vec2<f32>(0.0);
    if water.crust.a > 0.0 {
        var cover = water.crust.a;
        // More of it gathers where the liquid is shallow, along a bank.
@if(DEPTH_PREPASS) {
        cover = cover + (1.0 - cover) * (1.0 - smoothstep(0.05, 0.6, deep)) * 0.7;
}
        // Waves pull it apart: where the surface is steep or stretched the
        // cracks open.
        let strain = clamp(length(sea.slope) * 1.2 + max(-sea.squeeze, 0.0) * 1.5 + length(slope) * 0.8, 0.0, 1.0);
        cover *= 1.0 - 0.45 * strain;
        let drift = (run * 0.85 + vec2<f32>(0.011, -0.007)) * time;
        crust = crust_at(rest - drift + wobble, cover, water.liquid.z);
        // A bubble that bursts breaks it, and the liquid under shows.
        crust.cover *= 1.0 - bubbles.hole;
        crust.height *= 1.0 - bubbles.hole;
        // So does a thing moving through it, and it heals behind.
        crust.cover *= 1.0 - wake.x;
        crust.height *= 1.0 - wake.x;
        crust.heat = max(crust.heat, min(wake.x * 2.0, 1.0) * 0.95);
        crust.heat = max(crust.heat, bubbles.hole);
        // The crust is stiff: the ripples and the bubbles' rings move it
        // less than the liquid, and the swell carries it as it is.
        slope = mix(slope, slope * 0.15 + crust.bump, crust.cover);
    }
    // Slag: lumpy islands over the crust and the melt, slower than either,
    // that the waves break up. They do not glow.
    var slag_cover = 0.0;
    var slag_height = 0.0;
    var slag_shade = 1.0;
    if water.slag.a > 0.0 {
        let strain = clamp(length(sea.slope) * 1.2 + max(-sea.squeeze, 0.0) * 1.5 + length(slope) * 0.8, 0.0, 1.0);
        let size = water.bubbles.z;
        let drift = (run * 0.55 + vec2<f32>(-0.006, 0.009)) * time;
        let slag_at = rest - drift + wobble * 0.5 + vec2<f32>(31.7, 12.9);
        let slag = crust_at(slag_at, water.slag.a * (1.0 - 0.5 * strain), size);
        slag_cover = slag.cover * (1.0 - bubbles.hole);
        slag_height = slag.height * (1.0 - bubbles.hole);
        // A thing moving through it pushes it aside, into a bank by its way.
        slag_cover = clamp(slag_cover * (1.0 - wake.x) + wake.y * 0.7, 0.0, 1.0);
        slag_height = max(slag_height * (1.0 - wake.x), wake.y);
        // Lumps: darker in the hollows between them, lighter on top.
        let lumps = foam_texel(slag_at * 1.9 / size).g;
        slag_shade = slag.shade * (0.6 + 0.7 * lumps);
        crust.heat *= 1.0 - slag_cover;
        slope = mix(slope, slope * 0.1 + slag.bump * 2.2 + (vec2<f32>(lumps) - 0.5) * 0.3, slag_cover);
    }
    // A rim where it meets something: congealed, thickened, or a mineral
    // crust, a ragged band as wide as asked.
    var rim_cover = 0.0;
@if(DEPTH_PREPASS) {
    if water.film.z > 0.0 {
        let ragged = foam_texel(rest * 0.6 / water.film.z).b;
        let reach = water.film.z * (0.55 + 0.7 * ragged);
        rim_cover = 1.0 - smoothstep(reach * 0.3, reach, deep);
        crust.heat *= 1.0 - rim_cover;
    }
}
    // How much of the surface is covered by something that is not the
    // liquid: crust, slag or rim.
    let layers = 1.0 - (1.0 - crust.cover) * (1.0 - slag_cover) * (1.0 - rim_cover);
    // They stand over the liquid: the crust's plates over their cracks, the
    // slag over the crust; their edges catch the light. (The rim is a band
    // by depth, too ragged a height to bevel.)
    if water.crust.a > 0.0 || water.slag.a > 0.0 {
        let raised = crust.height * min(water.liquid.z * 0.05, 0.08)
            + slag_height * min(water.bubbles.z * 0.08, 0.1);
        slope += world_gradient(raised, position.xz);
    }
    // What of the liquid that shows is hottest: a skin cools on it in
    // streaks that it carries, and where a bubble has burst it is fresh.
    if water.glow.a > 0.0 {
        let skin = ripples((rest - run * time * 0.85 + wobble) * 0.37 + vec2<f32>(time * 0.013, 0.0)).z;
        let fresh = smoothstep(0.15, 0.85, skin);
        // (Deeper streaks between plates of crust; a bare melt is more even.)
        let skin_depth = select(0.25, 0.45, water.crust.a > 0.0);
        crust.heat *= mix(1.0 - skin_depth + skin_depth * fresh, 1.0, bubbles.hole);
    }
    var normal = normalize(vec3<f32>(-sea.slope.x - slope.x - form_tilt.x, 1.0 - sea.squeeze, -sea.slope.y - slope.y - form_tilt.y));

    // Foam. Where the water meets something: within `tune.z` (10 cm) of
    // it, or less where the water itself is a film thinner than that. The
    // water laps: the line reaches a little further out and back as the
    // ripples pass and over a few seconds, and is a little heavier here
    // than there, so it is not a stripe painted round everything.
    let lap_ripple = ripples(rest * per_metre * 0.5 + vec2<f32>(time * 0.023, -time * 0.017)).z;
    let lap = 0.5 + 0.5 * sin(time * 0.8 + lap_ripple * 6.283);
    let reach = water.tune.z * (0.8 + 0.4 * lap);
    var edge = (1.0 - smoothstep(0.0, min(reach, 0.4 * column), deep)) * (0.85 + 0.3 * lap_ripple);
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
        let carried = ripples(along).z;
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
        surf *= water.tune.w;
        wash_new *= water.tune.w;
        wash_left *= water.tune.w;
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
    let made = clamp(edge * water.tune.y + breaking + surf + wash_new + rush + max(stirred.z - 0.45, 0.0) * 1.5 + bubbles.burst * 0.8, 0.0, 1.0) * setting;
    let left = clamp(streaks + trail * 0.8 + wash_left + stirred.z * 0.7 + bubbles.hole * 0.5, 0.0, 1.0) * setting;
    // The water carries its foam. Water that fills runs a different way in
    // every cell, which would tear the pattern: there it stays where it is.
    var carried_by = run * time * 0.6;
    if fills {
        carried_by = vec2<f32>(0.0);
    }
    let froth = foam_at(rest - carried_by, made, left, slope, time);
    // Foam lies on the liquid, not on its crust.
    let foam = froth.cover * (1.0 - layers);

    // Water is not only a filter. What is in it scatters light back: the
    // more water in the way, the less of the bed shows (the material's own
    // absorption, with the real depth) and the more of the water's own
    // colour, lit like any matt surface: a muddy flood is brown in the sun,
    // darker in the shade, and not black.
    var clear = exp(-through / water.body.a);
    // Silt in it shows its colour through even a little of it.
    clear *= 1.0 - water.film.y * (1.0 - exp(-through * 4.0));
    // Its colour goes from its shallows' to its depth's.
    let own = mix(water.shallow.rgb, water.body.rgb, 1.0 - exp(-deep / water.body.a)) * (1.0 - 0.45 * wake.x);
    // (Where something went through it, what was under the top is stirred up:
    // darker.)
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
    // A metal has none: its light is all reflected.
    var body = lit * own * 0.6 * (1.0 - clear) * (1.0 - foam) * (1.0 - layers) * (1.0 - water.film.w);
    // A bubble's film holds the liquid's colour, lit, and its froth's: it
    // stands out of the surface.
    body += lit * mix(water.body.rgb, water.froth.rgb, 0.5) * bubbles.dome * 0.35 * (1.0 - layers);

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
        let one = ripples(came_through * 0.31 + vec2<f32>(time * 0.021, time * 0.013)).z;
        let other = ripples(came_through * 0.37 - vec2<f32>(time * 0.017, -time * 0.019)).z;
        let lines = pow(clamp(1.0 - abs(one - other) * 5.0, 0.0, 1.0), 5.0);
        // They need some water to gather in, and are lost in a lot of it.
        let gathered = smoothstep(0.03, 0.4, deep) * (1.0 - smoothstep(2.0, 6.0, deep));
        caustics = lit * lines * gathered * clear * (1.0 - foam) * 0.55 * (1.0 - water.film.y);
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
    let lace = clamp(water.body.rgb * 1.6 + vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0));
    // Its own colour is the liquid's foam colour: white for water.
    let froth_colour = mix(lace, vec3<f32>(1.0), froth.thick) * froth.shade * water.froth.rgb;
    pbr_input.N = normalize(normal + vec3<f32>(froth.bump.x, 0.0, froth.bump.y));
    pbr_input.material.base_color = vec4<f32>(mix(vec3<f32>(1.0), froth_colour, foam), 1.0);
    pbr_input.material.specular_transmission *= (1.0 - foam * (0.7 + 0.3 * froth.thick)) * window;
    pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, 0.92, foam);
    // What floats on it or rims it is matt rock, scum or a deposit (the rim
    // as wet as the liquid): nothing is seen through it. Slag lies over the
    // crust, and the rim over both.
    if water.crust.a > 0.0 || water.slag.a > 0.0 || water.film.z > 0.0 {
        // Their colour and roughness, each weighed by how much of it shows.
        var laid = vec4<f32>(water.crust.rgb * crust.shade * crust.cover, crust.cover);
        var laid_rough = 0.85 * crust.cover;
        laid = vec4<f32>(water.slag.rgb * slag_shade, 1.0) * slag_cover + laid * (1.0 - slag_cover);
        laid_rough = 0.92 * slag_cover + laid_rough * (1.0 - slag_cover);
        laid = vec4<f32>(water.rim.rgb, 1.0) * rim_cover + laid * (1.0 - rim_cover);
        laid_rough = roughness * rim_cover + laid_rough * (1.0 - rim_cover);
        // What the surface sends back as a matt one is its colour less what
        // goes through it: the liquid's share of that, and the layers'.
        let through_before = pbr_input.material.specular_transmission;
        let matt = pbr_input.material.base_color.rgb * (1.0 - through_before) * (1.0 - layers) + laid.rgb;
        let through_now = through_before * (1.0 - layers);
        // (Where there is little of them, the colour stays the liquid's: it
        // also tints what is seen through it.)
        let laid_base = min(matt / max(1.0 - through_now, 1e-4), vec3<f32>(1.0));
        pbr_input.material.base_color = vec4<f32>(mix(pbr_input.material.base_color.rgb, laid_base, clamp(layers * 8.0, 0.0, 1.0)), 1.0);
        pbr_input.material.specular_transmission = through_now;
        pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, laid_rough / max(layers, 1e-4), layers);
        pbr_input.material.metallic *= 1.0 - layers;
        caustics *= 1.0 - layers;
    }
    // A form has hollows and crests: the hollows are darker, out of the
    // sky's light, and the crests glossier, wetter.
    if water.form.x > 0.5 {
        let cavity = mix(0.5, 1.0, smoothstep(-0.9, 0.4, form_here));
        let crest = smoothstep(0.0, 0.8, form_here);
        pbr_input.diffuse_occlusion *= cavity;
        pbr_input.specular_occlusion *= mix(0.6, 1.0, cavity);
        body *= cavity;
        pbr_input.material.perceptual_roughness = clamp(pbr_input.material.perceptual_roughness * mix(1.4, 0.5, crest), 0.02, 1.0);
    }
    // A metal reflects in its own colour.
    if water.film.w > 0.0 {
        let metal = water.body.rgb / max(max(water.body.r, max(water.body.g, water.body.b)), 1e-3) * 0.85;
        pbr_input.material.base_color = vec4<f32>(mix(pbr_input.material.base_color.rgb, metal, water.film.w * (1.0 - layers)), 1.0);
    }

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
        mirrored = mirror_texel(clamp(at, vec2<f32>(0.002), vec2<f32>(0.998)));
        // With the sky drawn in it (look.z 2), the picture is whole: the sky
        // is drawn with no coverage, but it is there.
        if water.look.z > 1.5 {
            mirrored.a = 1.0;
        }
        // As much of it as the sheet asks for: the sky's light fills the
        // rest, as it does with no mirror.
        mirrored.a = clamp(mirrored.a, 0.0, 1.0) * (1.0 - foam) * water.tune.x;
        // A rough surface blurs it to the sky's light, and a crust has none.
        mirrored.a *= (1.0 - smoothstep(0.1, 0.6, roughness)) * (1.0 - layers);
    }
    // Where the mirror has the scene, the sky's light is not also reflected.
    pbr_input.specular_occlusion = pbr_input.specular_occlusion * (1.0 - mirrored.a);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);

    // Water reflects 2% head on and everything at a glance (another liquid
    // as its index has it).
    let facing = clamp(dot(normal, towards_eye), 0.0, 1.0);
    let fresnel = water.froth.a + (1.0 - water.froth.a) * pow(1.0 - facing, 5.0);
    // Light goes into foam and comes out all over it: it is brighter than
    // a matt white surface turned from the sun would be.
    let glow = lit * foam * froth.thick * 0.3 * water.froth.rgb;
    out.color = vec4<f32>(out.color.rgb + body + caustics + glow + mirrored.rgb * mirrored.a * fresnel, out.color.a);

    // A thin film on it (oil) shows bands of colour: light reflected off
    // its top and its bottom adds or cancels by the film's thickness, which
    // the liquid swirls, and by the angle it is seen at.
    if water.film.x > 0.0 {
        let film_at = rest - run * time * 0.85;
        let swirl = ripples(film_at * 0.13 + vec2<f32>(time * 0.004, 0.0)).z
            + 0.5 * ripples(film_at * 0.41 - vec2<f32>(0.0, time * 0.006)).z;
        let path = swirl * 2.4 + (1.0 - facing) * 0.8 + wake.x * 1.5;
        // It lies in slicks, thicker here and gone there.
        let slick = smoothstep(0.35, 0.75, ripples(film_at * 0.07 + vec2<f32>(0.0, time * 0.002)).z);
        let bands = 0.5 + 0.5 * cos(6.2832 * (path * vec3<f32>(1.0, 1.21, 1.47) + vec3<f32>(0.0, 0.25, 0.55)));
        let shows = water.film.x * slick * (1.0 - foam) * (1.0 - layers) * (0.15 + 0.85 * fresnel);
        out.color = vec4<f32>(out.color.rgb + lit * bands * bands * shows * 0.06 + mirrored.rgb * mirrored.a * (bands - 0.5) * shows, out.color.a);
    }

    // A liquid that is hot gives off light: in nits, through the camera's
    // exposure, as an emissive surface's. As a hot body's, its colour goes
    // with its temperature, and its light as a high power of it: the middle
    // of a crack is yellow and bright, its edges a dull red.
    if water.glow.a > 0.0 {
        let heat = clamp(crust.heat, 0.0, 1.0);
        var colour = water.glow.rgb;
        if water.liquid.x > 0.0 {
            colour = blackbody(water.liquid.x * mix(0.55, 1.08, heat));
        }
        // Foam and a film of froth over it hide it.
        let shown = (1.0 - foam * froth.thick) * select(1.0, 0.25, !is_front);
        out.color = vec4<f32>(out.color.rgb + colour * water.glow.a * pow(heat, 4.0) * shown * view.exposure, out.color.a);
    }

    out.color = main_pass_post_lighting_processing(pbr_input, out.color);

    // The water has no edge to it. Where it runs out over ground, the last
    // few centimetres of it give way to the ground as it is drawn without
    // water (the picture Bevy keeps for seeing through things), so there is
    // no line where the sheet meets the sand, and none where it meets a
    // wall. The band is wider far off, where a few centimetres are less
    // than a pixel.
@if(DEPTH_PREPASS && VIEW_TRANSMISSION_TEXTURE) {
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
