# CORTAO

CORTAO (Circular Occluder Ray-Traced Ambient Occlusion) is the ambient
occlusion technique implemented by the `bevy_cortao` crate. This
document covers the algorithm, its Bevy integration, its settings and its
measured quality. For the project as a whole, see the [README](../README.md).

`bevy_cortao` implements
**[CORTAO](https://github.com/theagentd/CORTAO)** for **Bevy 0.20** in
portable WGSL.

CORTAO is a physically based screen-space ambient occlusion technique. Instead
of horizon-based hemisphere slices (GTAO), it builds a screen-space proxy made
of circular occluders and ray-traces a fixed set of golden-angle rays against
them. The result is occlusion plus bent normals.

`bevy_cortao` ports the reference implementation's three compute passes to WGSL
so they run through Bevy's wgpu renderer on Vulkan, DirectX 12 and Metal.
WebGPU is not validated. No HLSL `Gather` on integer textures, Shader Model
6.7, or 16-bit arithmetic is required.

## Quick start

```toml
[dependencies]
bevy = "0.20"
bevy_cortao = { path = "path/to/bevy_cortao" }
```

```rust
use bevy::prelude::*;
use bevy_cortao::{Cortao, CortaoPlugin};

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins(CortaoPlugin)
        .add_systems(Startup, setup)
        .run();
}

fn setup(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 2.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
        Cortao::default(),
        Msaa::Off,
    ));
}
```

`Cortao` automatically requires `DepthPrepass` and `NormalPrepass`. The plugin
also enforces `Msaa::Off` for CORTAO cameras, because the algorithm samples
single-sample depth and normal buffers.

When using `CortaoPlugin` on its own, do not also add Bevy's
`ScreenSpaceAmbientOcclusion` to the same camera. Remove it or disable it to
avoid applying two AO techniques. `bevy_render_targets` adds it deliberately, as
the bridge into Bevy's PBR ambient path.

## Relationship to Bevy

This is a **standalone crate**. It depends on the published `bevy = "0.20.1"`
crate; it does not fork or vendor Bevy, and it does not replace Bevy's
renderer. (The workspace around it applies local patches to five crates:
`wgpu-hal`, `bevy_render`, `bevy_render_macros`, `bevy_pbr` and
`bevy_post_process`; see `patches/README.md`. The crate does not need
them.)

The plugin adds compute pipelines and render systems to Bevy's existing
`Core3d` schedule, uses Bevy's standard `DepthPrepass` / `NormalPrepass`
textures, and composites through Bevy's normal `ViewTarget` post-processing
path. It uses Bevy's public low-level renderer APIs (`RenderApp`,
`RenderStartup`, `ViewQuery`, `TextureCache`, `PipelineCache`,
`SpecializedRenderPipelines`, etc.).

Those APIs are public but version-sensitive. Pin Bevy `0.20.x` and expect some
porting work when moving to a future Bevy minor release, as with any advanced
render-graph feature.

## How it maps onto Bevy

The reference implementation is split into three compute passes:

| Pass | Implementation |
| --- | --- |
| Prepass | Linearizes Bevy's reverse-Z depth and packs a low-precision sphere-map-encoded view-space normal into the low bits of an `R32Uint`. |
| Mip chain | Fills the levels of the packed-data texture in a separate compute pass, one dispatch per level. Generating mips explicitly keeps the number of storage-texture bindings low and portable. |
| Main pass | Builds circular occluders, traces 16 golden-angle rays, and writes occlusion + bent normal packed with `pack4x8snorm`. With `half_resolution` it does so for one pixel in four. |
| Filter | A 5-tap depth/normal-aware bilateral prefilter that prepares the result for an external temporal filter. With `half_resolution` the same five taps rebuild the full-resolution buffer from the traced pixels. |
| Composite | Optional full-screen pass that multiplies the camera color by occlusion. |

The occluder lookup table (`24x24x16`, 16 rays) and bent-normal lookup table
(2^16 entries) are generated on startup, so the crate ships no platform-specific
binary assets.

## Configuration

Add or modify `Cortao` on the camera:

```rust
Cortao {
    max_radius: 1.4,
    max_screenspace_radius_height_ratio: 0.24,
    mip_bias: -4.0,
    max_slope_compensation: 4.0,
    backface_threshold: 0.5,
    backface_boost: 0.0,
    filter_depth_sensitivity: 512.0,
    filter_normal_sensitivity: 128.0,
    random_seed: 0,
    display: CortaoDisplay::Composite,
    strength: 1.0,
    half_resolution: false,
    enabled: true,
}
```

| Field | Meaning |
| --- | --- |
| `max_radius` | Maximum world-space occlusion radius. Choose relative to your scene scale. |
| `max_screenspace_radius_height_ratio` | Maximum screen-space radius as a fraction of viewport height. Recommended `0.1..=0.25`. |
| `mip_bias` | Packed-buffer mip bias. Reference default `-4.0`. |
| `max_slope_compensation` | Maximum occluder enlargement for view-angle compensation. Must be `>= 1.0`. `4.0` is the reference; `2.0` is closer on foliage (see the measurements below). |
| `backface_threshold` | Heuristic threshold for back-facing occluders. |
| `backface_boost` | Extra slope compensation for back-facing occluders, `0..=1`. |
| `filter_depth_sensitivity` | Depth sensitivity of the spatial prefilter. |
| `filter_normal_sensitivity` | Normal sensitivity of the spatial prefilter. |
| `random_seed` | Per-pixel rotation seed. Leave at `0` when no temporal filter is used. Under a temporal filter, change it once per rendered frame (from `FrameCount`, not from a clock). A seed that holds for two frames leaves the screen-fixed noise in place while the jitter moves the scene, and the occlusion shakes. |
| `display` | `Composite` (multiply scene color), `VisualizeOcclusion`, `VisualizeBentNormal`, or `SceneOnly` (A/B comparison). |
| `strength` | Strength of the occlusion, applied to the buffer itself: `0.0` is none, `1.0` is as computed (physically correct). |
| `half_resolution` | Trace one pixel in four and let the filter rebuild the full-resolution buffer. It takes about 40% of the GPU time and gives the same average brightness under TAA. But the rebuild leaves 2x2 blotches a temporal filter cannot remove, worst under an upscaler (which already traces below output resolution). `false` is the reference and the demo's default. |
| `enabled` | Keeps the settings on the camera while a higher-level selector temporarily disables CORTAO. |

## Using the raw output

The filtered AO + bent-normal buffer is a viewport-sized `R32Uint` texture. Each
texel is packed with `pack4x8snorm` as:

```text
(occlusion, bent_normal.x, bent_normal.y, bent_normal.z)
```

Occlusion is in `[0, 1]`; the bent normal is in **view space**. To apply AO only
to ambient light (physically correct), query `CortaoViewResources` from a render
world system and use `filtered_output` in your lighting pipeline instead of the
built-in composite pass.

`CortaoViewResources` also has the packed depth and normal data the passes work
from: `packed`, one `R32Uint` texture with `mip_count` levels, and
`packed_mip_views`, a view of each level.

CORTAO does not include temporal filtering. The reference implementation also
expects an external temporal filter (TAA, DLSS, FSR, XeSS, etc.) to denoise the
output. The spatial filter is intentionally sparse so it does not destroy detail
before temporal accumulation.

## Bevy features

The crate depends on Bevy's default features for the example. If you use
`bevy` with `default-features = false`, enable at least `bevy_pbr`,
`bevy_core_pipeline`, `bevy_render`, `bevy_shader`, `bevy_asset`, `bevy_log`,
and `bevy_camera`.

## Platform notes

* **Native (Vulkan / DX12 / Metal):** supported.
* **WebGPU:** written to run when Bevy's `webgpu` feature is enabled; not
  validated (see [support_matrix.md](support_matrix.md)).
* **WebGL2:** not supported. The technique requires compute shaders.
* **MSAA:** must be off. The plugin enforces this for CORTAO cameras.
* **Orthographic cameras:** supported; depth linearization and unprojection use
  Bevy's reverse-Z orthographic convention.
* **Custom projections:** the depth linearization assumes Bevy's built-in
  infinite reverse-Z perspective projection or reverse-Z orthographic
  projection. Custom clip planes or non-reverse depth conventions are not
  supported without adapting the prepass shader.

## Differences from the reference implementation

* Fixed at 16 samples / 16 rays in the shader constants. The reference exposes
  these as compile-time permutations; changing them here requires editing the
  WGSL constants (or generating a variant).
* The mip chain is generated in separate dispatches instead of one pass writing
  every mip, to keep storage-texture bindings portable.
* The spatial filter is evaluated per pixel over the same sparse cross pattern,
  rather than using a 2x2 gather-based block.
* No temporal filter is bundled.
* Lookup tables are generated at runtime instead of loaded from precomputed
  `.bin`/`.dds` assets.

## Measured against ray-traced occlusion

The demo can trace the ambient occlusion against the scene's triangles
(`BRT_AO_REFERENCE=1`, see [demo.md](demo.md)): cosine-weighted rays as
long as CORTAO's radius, with cut-out foliage tested against its alpha. The
picture lit with that occlusion is the reference. The numbers are each
technique's picture brightness relative to it, in regions of two views of a
large dense test scene that has since been removed from the project
(1600x900, 0.75 m radius, 2026-12-06). 1.000 is the reference, below it is too
dark.

| Region | No AO | CORTAO, slope 4 | CORTAO, slope 2 | CORTAO, slope 1 | Bevy VBAO | CACAO |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| View 1: hedge | 1.307 | 0.880 | 0.929 | 1.009 | 1.035 | 1.079 |
| View 1: second hedge | 1.290 | 0.913 | 0.963 | 1.041 | 1.064 | 1.120 |
| View 1: tree | 1.186 | 0.982 | 1.005 | 1.047 | 1.052 | 1.065 |
| View 1: wall | 1.188 | 0.960 | 0.985 | 1.029 | 0.997 | 1.036 |
| View 1: doorway | 1.232 | 1.007 | 1.041 | 1.093 | 1.078 | 1.110 |
| View 2: hedge | 1.241 | 0.935 | 0.981 | 1.050 | 1.037 | 1.079 |
| View 2: trees | 1.160 | 1.003 | 1.025 | 1.061 | 1.043 | 1.058 |
| View 2: shop front | 1.066 | 1.010 | 1.018 | 1.028 | 1.001 | 0.998 |
| View 2: wall | 1.168 | 1.011 | 1.024 | 1.056 | 0.976 | 0.985 |
| View 2: street | 1.022 | 0.998 | 1.003 | 1.008 | 0.927 | 0.974 |
| Sum of the differences, 16 regions | | 0.42 | 0.35 | 0.56 | 0.48 | 0.64 |
| Largest difference | | 12% | 7% | 9% | 8% | 12% |

- On solid geometry CORTAO at the reference slope compensation of 4 is within
  1 to 2% of the traced result, closer than either other technique.
- On hedges it is 7 to 12% too dark. Slope compensation enlarges an occluder
  whose normal is turned away from the viewer. That is right for a continuous
  surface seen at an angle and wrong for leaf cards, whose normals are
  unrelated to how much of them a pixel sees.
- `max_slope_compensation: 2.0` halves that excess for 1% on solid geometry
  and has the smallest total difference. The demo uses 2; the default
  of this crate stays at the reference's 4.
- What is left on hedges at 2 (2 to 9% depending on the hedge) was looked
  into on 2026-12-06 and stays. Telling leaf cards from surfaces by the
  depth around each sample (compensation off where the depth is not flat)
  brings the hedges to within 1%. It also makes walls, doorways, trees and kerbs
  2 to 4% lighter, because window grilles, mouldings and branches are not
  flat either and need the compensation. Over 18 regions the sum of the
  differences was 0.39 before and 0.38 to 0.41 with the variants tried, for
  four more depth reads a pixel.

GPU time of the whole technique, same views (Vulkan):

| GPU | CORTAO | CORTAO, half resolution | Bevy VBAO | CACAO (half resolution) |
| --- | ---: | ---: | ---: | ---: |
| Intel Iris Xe | 5.6 ms | 2.3 ms | 3.5 ms | 2.7 ms |
| AMD RX 6850M XT | 0.73 ms | 0.30 ms | 0.45 ms | 0.58 ms |

With `half_resolution` the picture under TAA is the same to within 0.2% of
brightness in every region measured.

HBAO was added after these measurements and is in neither table. Against
the same reference in view 2 alone (RX 6850M XT, Vulkan,
1600x900, 2026-12-06, CORTAO at slope 2, CACAO and HBAO at half resolution):

| Region | No AO | CORTAO | HBAO | CACAO |
| --- | ---: | ---: | ---: | ---: |
| Hedge | 1.234 | 0.985 | 1.124 | 1.070 |
| Second hedge | 1.070 | 1.007 | 1.037 | 1.028 |
| Trees | 1.091, 1.092 | 1.007, 1.022 | 1.044, 1.042 | 1.034, 1.029 |
| Wall | 1.070 | 1.022 | 0.998 | 0.996 |
| Shop front | 1.057 | 1.019 | 1.024 | 1.018 |
| Street | 1.024 | 1.008 | 1.020 | 0.933 |
| Kerb | 1.073 | 1.027 | 1.011 | 0.944 |
| Sum of the differences, 9 regions | 0.72 | 0.13 | 0.31 | 0.31 |

HBAO is right on walls and kerbs and too light in foliage. It took 0.46 ms at
half resolution and 0.88 ms at full, next to 0.68 ms for CACAO (half
resolution) and 0.38 ms for CORTAO (half resolution) in the same view. It runs
on the Iris Xe, the RTX 3050 Ti and the A18 Pro too (the benchmark was run with
it on each). Its GPU time was measured on the RX 6850M XT only.

## Licence

MIT, Copyright (c) 2026 ZERO ONE WORKS (01.ws, 01-ws). The CORTAO reference
implementation is third-party, by Daniel Isheden, under the MIT licence; its
notice is in [../THIRD_PARTY_LICENSES.md](../THIRD_PARTY_LICENSES.md). See
[../LICENSE](../LICENSE).
