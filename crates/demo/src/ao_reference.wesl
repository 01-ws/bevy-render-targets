// Ray-traced ambient occlusion: the reference the screen-space techniques are
// measured against.
//
// For every pixel, rays leave the surface with a cosine-weighted spread around
// its normal and stop at the occlusion radius. The fraction that gets away is
// the pixel's ambient visibility, which is what CORTAO, VBAO and CACAO each
// estimate from the depth buffer. The result is averaged over frames while the
// camera stands still, and written where the lighting reads ambient occlusion.
//
// Solari's scene treats every triangle as solid. Cut-out materials are tested
// here instead: a hit on a texel that the material's alpha mask removes lets
// the ray go on.

import bevy_pbr::render::utils::{rand_f, sample_cosine_hemisphere};
import bevy_render::view::View;
import bevy_solari::scene::bindings::{
    trace_ray, load_vertices, textures, samplers, materials, material_ids, geometry_ids,
    TEXTURE_MAP_NONE,
};

enable wgpu_ray_query;
enable wgpu_binding_array;

struct Params {
    /// Length of the rays, in metres.
    radius: f32,
    /// Frames already in the average.
    frames: f32,
    /// Changes every frame.
    seed: u32,
    /// Rays per pixel and frame.
    rays: u32,
}

@group(1) @binding(0) var depth_texture: texture_depth_2d;
@group(1) @binding(1) var normal_texture: texture_2d<f32>;
@group(1) @binding(2) var accumulation: texture_storage_2d<r32float, read_write>;
@if(AO_R32)
@group(1) @binding(3) var ao_output: texture_storage_2d<r32float, write>;
@if(!AO_R32)
@group(1) @binding(3) var ao_output: texture_storage_2d<r16float, write>;
@group(1) @binding(4) var<uniform> view: View;
@group(1) @binding(5) var<uniform> params: Params;

/// Alpha below this is a hole in a cut-out material.
const ALPHA_CUTOFF: f32 = 0.5;
/// How many holes one ray may pass through.
const MAX_CUTOUTS: u32 = 8u;

/// Whether anything stands in the ray's way within the radius.
fn occluded(origin: vec3<f32>, direction: vec3<f32>, t_min: f32) -> bool {
    var start = t_min;
    for (var i = 0u; i < MAX_CUTOUTS; i++) {
        let hit = trace_ray(origin, direction, start, params.radius, RAY_FLAG_NONE);
        if hit.kind == RAY_QUERY_INTERSECTION_NONE {
            return false;
        }

        let material = materials[material_ids[hit.instance_custom_data]];
        if material.base_color_texture_id == TEXTURE_MAP_NONE {
            return true;
        }

        let vertices = load_vertices(geometry_ids[hit.instance_custom_data], hit.primitive_index);
        let barycentrics = vec3(1.0 - hit.barycentrics.x - hit.barycentrics.y, hit.barycentrics);
        let uv = mat3x2(vertices[0].uv, vertices[1].uv, vertices[2].uv) * barycentrics;
        let alpha = textureSampleLevel(
            textures[material.base_color_texture_id],
            samplers[material.base_color_texture_id],
            uv,
            0.0,
        ).a;
        if alpha >= ALPHA_CUTOFF {
            return true;
        }
        start = hit.t + 1e-4;
    }
    return true;
}

@compute @workgroup_size(8, 8, 1)
fn trace(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(depth_texture);
    if any(id.xy >= size) {
        return;
    }
    let pixel = vec2<i32>(id.xy);

    let depth = textureLoad(depth_texture, pixel, 0);
    if depth == 0.0 {
        // Sky.
        textureStore(accumulation, pixel, vec4(1.0));
        textureStore(ao_output, pixel, vec4(1.0));
        return;
    }

    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    let ndc = vec2(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let world = view.world_from_clip * vec4(ndc, depth, 1.0);
    let position = world.xyz / world.w;

    // The shading normal the screen-space techniques read. One that faces
    // away from the viewer is mirrored to the viewer's side, as CORTAO does.
    var normal = normalize(textureLoad(normal_texture, pixel, 0).rgb * 2.0 - 1.0);
    let to_viewer = normalize(view.world_position - position);
    let facing = dot(normal, to_viewer);
    if facing < 0.0 {
        normal = normalize(normal - 2.0 * facing * to_viewer);
    }

    // Off the surface by a little more than the depth buffer's error.
    let distance = length(view.world_position - position);
    let bias = 1e-3 * max(distance, 1.0);
    let origin = position + normal * bias;

    var rng = id.x + id.y * size.x + params.seed * 5782582u;
    var open = 0.0;
    for (var i = 0u; i < params.rays; i++) {
        let direction = sample_cosine_hemisphere(normal, &rng);
        if !occluded(origin, direction, bias) {
            open += 1.0;
        }
    }
    let visibility = open / f32(params.rays);

    let average = mix(
        textureLoad(accumulation, pixel).r,
        visibility,
        1.0 / (params.frames + 1.0),
    );
    textureStore(accumulation, pixel, vec4(average));
    textureStore(ao_output, pixel, vec4(average));
}
