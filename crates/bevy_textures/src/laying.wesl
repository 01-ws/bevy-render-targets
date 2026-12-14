// How a material's textures are laid over a surface (see lib.rs): the part
// the main pass and the prepass share. Both draw the surface from the same
// readings, so the normals the prepass writes are the normals of the
// picture.
//
// A reading is one place to read the material's textures at, and the share
// it has of the pixel. There are up to six: two sizes of the texture
// (scales.rs), and at each the three cells nearest the pixel (cells.rs).

import bevy_pbr::render::mesh_view_bindings::view;

struct Laying {
    /// x: cells to one repeat of the texture; 0 is no cells. y: the most a
    /// cell's copy is turned, in radians. z: how sharply one copy gives way
    /// to the next.
    cells: vec4<f32>,
    /// x: the distance, in metres, up to which the texture is its own size;
    /// 0 is one size at every distance. y: how many times larger each next
    /// size is. z: how much of its relief a size keeps of the one before.
    scales: vec4<f32>,
    /// x: how much the brightness wanders. y: over how many metres.
    wander: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> laying: Laying;

/// The most readings a pixel is drawn from.
const READINGS: i32 = 6;

/// One place the material's textures are read at.
struct Reading {
    /// Where, in the texture's own coordinates.
    uv: vec2<f32>,
    /// The cosine and the sine of how far the texture is turned there.
    turn: vec2<f32>,
    /// The share this reading has of the pixel. They sum to 1.
    share: f32,
    /// How much of the normal map's relief it keeps, 0 to 1.
    relief: f32,
}

/// Three chances, 0 to 1, that are a cell's own.
fn chances(cell: vec2<i32>) -> vec3<f32> {
    let at = vec2<f32>(cell);
    var p = fract(vec3<f32>(at.xyx) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yxz + 33.33);
    return fract((p.xxy + p.yzz) * p.zyx);
}

/// A smooth wander, 0 to 1, over `at`.
fn wander_at(at: vec2<f32>) -> f32 {
    let cell = vec2<i32>(floor(at));
    let share = fract(at);
    let eased = share * share * (3.0 - 2.0 * share);
    let a = chances(cell).x;
    let b = chances(cell + vec2<i32>(1, 0)).x;
    let c = chances(cell + vec2<i32>(0, 1)).x;
    let d = chances(cell + vec2<i32>(1, 1)).x;
    return mix(mix(a, b, eased.x), mix(c, d, eased.x), eased.y);
}

/// How bright the surface is at a place in the world, about 1: it wanders
/// in patches metres across, with smaller ones on them.
fn brightness(world: vec3<f32>) -> f32 {
    if laying.wander.x <= 0.0 {
        return 1.0;
    }
    let at = (world.xz + world.y * vec2<f32>(0.37, 0.61)) / laying.wander.y;
    let patches = wander_at(at) * 0.65 + wander_at(at * 3.1 + vec2<f32>(17.3, 5.9)) * 0.35;
    return 1.0 + (patches - 0.5) * 2.0 * laying.wander.x;
}

/// `uv` turned by the angle whose cosine and sine are `turn`.
fn turned(uv: vec2<f32>, turn: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(turn.x * uv.x - turn.y * uv.y, turn.y * uv.x + turn.x * uv.y);
}

/// A surface's tangent where its texture is turned: a normal map is read
/// against the way the texture's U runs. (The sign is the one that goes
/// with the tangents Bevy makes: with it, a bump is lit from the same side
/// whichever way its cell is turned.)
fn turned_tangent(normal: vec3<f32>, tangent: vec4<f32>, turn: vec2<f32>) -> vec4<f32> {
    let across = cross(normal, tangent.xyz) * tangent.w;
    return vec4<f32>(turn.x * tangent.xyz + turn.y * across, tangent.w);
}

/// How many readings the settings ask for: 1, 2, 3 or 6. The same for
/// every pixel of a material.
fn reading_count() -> i32 {
    var count = 1;
    if laying.cells.x > 0.0 {
        count = 3;
    }
    if laying.scales.x > 0.0 {
        count = count * 2;
    }
    return count;
}

/// The readings for a pixel whose texture coordinates are `uv`, `distance`
/// metres from the eye. The first `reading_count()` of them count.
///
/// A reading keeps to its place in the list. The two sizes of the texture
/// keep to the two halves of it, the even sizes to the first and the odd
/// to the second; within a half, the three cells keep to the three colours
/// of the grid of cells. A reading then changes what it reads only where
/// its share is nothing, so its coordinates are smooth wherever it counts,
/// and the level of detail the texture is read at is chosen rightly.
fn readings(uv: vec2<f32>, distance: f32) -> array<Reading, 6> {
    var list: array<Reading, 6>;
    let with_cells = laying.cells.x > 0.0;
    let with_scales = laying.scales.x > 0.0;
    var per_size = 1;
    if with_cells {
        per_size = 3;
    }

    // The sizes: the texture as it is up to a distance, and from there one
    // that is larger by a step each time the distance grows by that step,
    // each fading into the next.
    var sizes: array<i32, 2>;
    var size_shares: array<f32, 2>;
    sizes[0] = 0;
    sizes[1] = 1;
    size_shares[0] = 1.0;
    size_shares[1] = 0.0;
    var size_count = 1;
    if with_scales {
        size_count = 2;
        let level = max(log(max(distance, 1e-3) / laying.scales.x) / log(laying.scales.y), 0.0);
        let low = i32(floor(level));
        let between = fract(level);
        let eased = between * between * (3.0 - 2.0 * between);
        let odd = low % 2;
        // The even size and the odd one of the two this distance is
        // between.
        sizes[0] = low + odd;
        sizes[1] = low + 1 - odd;
        size_shares[odd] = 1.0 - eased;
        size_shares[1 - odd] = eased;
    }

    for (var slot = 0; slot < size_count; slot = slot + 1) {
        let size = sizes[slot];
        // Each size is turned and shifted against the one before, so that
        // where two show together their repeats do not fall on each other.
        let angle = f32(size) * 2.39996;
        let size_turn = vec2<f32>(cos(angle), sin(angle));
        // (With one size there is no step to take a power of.)
        var larger = 1.0;
        var relief = 1.0;
        if with_scales {
            larger = pow(laying.scales.y, f32(size));
            relief = pow(laying.scales.z, f32(size));
        }
        let at = turned(uv, size_turn) / larger + f32(size) * vec2<f32>(0.37, 0.61);
        let first = slot * per_size;
        if !with_cells {
            list[first].uv = at;
            list[first].turn = size_turn;
            list[first].share = size_shares[slot];
            list[first].relief = relief;
            continue;
        }

        // The cells' middles are the corners of a grid of triangles. The
        // pixel is in one triangle: its three corners, and the share each
        // has of it (1 at the corner, 0 along the side across from it).
        let place = at * laying.cells.x;
        let skewed = vec2<f32>(place.x - place.y * 0.57735027, place.y * 1.15470054);
        let low = vec2<i32>(floor(skewed));
        let within = fract(skewed);
        let rest = 1.0 - within.x - within.y;
        // The triangle is the lower or the upper half of its square.
        let upper = step(0.0, -rest);
        let way = 2.0 * upper - 1.0;
        let flip = i32(upper);
        var corners: array<vec2<i32>, 3>;
        var corner_shares: array<f32, 3>;
        corners[0] = low + vec2<i32>(flip, flip);
        corners[1] = low + vec2<i32>(flip, 1 - flip);
        corners[2] = low + vec2<i32>(1 - flip, flip);
        // Sharper than their plain shares: two copies half through each
        // other are a blur of both.
        corner_shares[0] = pow(max(-rest * way, 0.0), laying.cells.z);
        corner_shares[1] = pow(max(upper - within.y * way, 0.0), laying.cells.z);
        corner_shares[2] = pow(max(upper - within.x * way, 0.0), laying.cells.z);
        let sum = corner_shares[0] + corner_shares[1] + corner_shares[2];
        for (var corner = 0; corner < 3; corner = corner + 1) {
            let cell = corners[corner];
            // The corners of every triangle have one each of three colours.
            let colour = ((cell.x - cell.y) % 3 + 3) % 3;
            // A cell's chance is its own, and not the same cell's at
            // another size.
            let chance = chances(cell + vec2<i32>(size * 17, size * 31));
            let cell_angle = (chance.z * 2.0 - 1.0) * laying.cells.y;
            let cell_turn = vec2<f32>(cos(cell_angle), sin(cell_angle));
            let index = first + colour;
            list[index].uv = turned(at, cell_turn) + chance.xy;
            list[index].turn = vec2<f32>(
                size_turn.x * cell_turn.x - size_turn.y * cell_turn.y,
                size_turn.y * cell_turn.x + size_turn.x * cell_turn.y,
            );
            list[index].share = size_shares[slot] * corner_shares[corner] / sum;
            list[index].relief = relief;
        }
    }
    return list;
}

/// How far a pixel at `world` is from the eye, in metres.
fn distance_to(world: vec3<f32>) -> f32 {
    return length(view.world_position - world);
}
