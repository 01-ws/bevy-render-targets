# CACAO

CACAO is the ambient occlusion technique from AMD's FidelityFX suite, ported to
WGSL in `bevy_render_targets` and selectable as `AoTechnique::Cacao`. This
document covers the algorithm as it is implemented here, how it fits the
renderer, what its settings do and what has been measured. For the project as a
whole, see the [README](../README.md); for the other techniques, see
[cortao.md](cortao.md) and the support matrix in
[support_matrix.md](support_matrix.md).

`crates/bevy_render_targets/src/cacao.rs` and its shader
`shaders/cacao.wgsl` are a WGSL port of the *technique*, not a line-for-line
port of AMD's shader. The adaptive sampling schedule, the depth/normal-aware
spatial denoise and the half-resolution path with a joint bilateral upsample
follow the reference design. The integration is kept small and readable, and the
places where it simplifies are listed under [Differences from FidelityFX
CACAO](#differences-from-fidelityfx-cacao).

The port reads Bevy's reverse-Z depth prepass and its normal prepass, the
inputs CORTAO and Bevy VBAO also read. It writes a
single-channel float AO texture through the same ambient-only bridge as CORTAO
and HBAO, so it can be switched on at runtime without touching the PBR path.

## Quick start

```rust
use bevy::prelude::*;
use bevy_render_targets::{AoTechnique, RenderExtrasPlugin, RenderFeatures};

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins(RenderExtrasPlugin)
        .add_systems(Startup, setup)
        .run();
}

fn setup(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 2.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
        RenderFeatures {
            ao: AoTechnique::Cacao,
            ..default()
        },
        Msaa::Off,
    ));
}
```

`RenderFeatures` is the selector. Setting `ao` to `AoTechnique::Cacao` makes the
plugin insert a `Cacao` component on the camera and copy the `cacao_*` fields of
`RenderFeatures` into it each frame. Inserting `Cacao` yourself works too, as
long as `RenderExtrasPlugin` is present. The component is public. The demo
starts from its `Default`, except that it sets `half_resolution` to `false`
unless `BISTRO_CACAO_HALF=1` is set.

In the Bistro demo, `BISTRO_AO=cacao` starts with CACAO and `O` cycles the AO
technique.

## What the technique does

CACAO is a horizon-based technique, like HBAO, but it spends its samples
unevenly. Around each pixel it walks a small number of screen-space slices
(directions). Along each slice it steps with a quadratically growing spacing:
dense against the centre pixel, sparse at the edge of the radius. Most of the
occlusion signal for a pixel comes from geometry close to it, so this schedule
buys more horizon information per sample than uniform marching does. That
scalability trick is the part of CACAO the port keeps most faithfully. It is
why the four quality presets differ only in how many slices and steps they take.

Three things follow from the design, and they are visible in the measurements
below:

* The result is single-channel occlusion. Unlike CORTAO there is no bent normal,
  so there is no specular occlusion and no directional information to reuse.
* The sampling pattern is sparse, so the raw buffer is noisy and needs the
  spatial denoise. A temporal filter (TAA or any upscaler) is what removes the
  rest of the noise in motion.
* Because samples are placed by screen-space distance, thin geometry near the
  camera and flat geometry at a grazing angle are where the approximation is
  weakest.

## How it maps onto the renderer

Three compute passes, all from one shader and one bind-group layout:

| Pass | Entry point | Resolution | Work |
| --- | --- | --- | --- |
| Ambient occlusion | `cacao_ao` | `ao_size` | Adaptive horizon sampling, occlusion averaged over the slices into `R16Float`. |
| Denoise | `cacao_denoise` | `ao_size` | 5x5 depth/normal-weighted average of the raw buffer. |
| Upsample | `cacao_upsample` | `full_size` | Joint bilateral 2x2 reconstruction from `ao_size` to the viewport, only when `half_resolution` is set. |

All three are dispatched with `@workgroup_size(8, 8, 1)` and
`div_ceil(8)` workgroup counts. The three passes share a single
`BindGroupLayout` of six entries. In order they are the depth prepass texture,
the normal prepass texture, two generic float textures, the `R16Float`
write-only storage texture and the uniform buffer. Each pass binds what it needs and fills
the rest with a 1x1 dummy texture, which is why the layout can stay one object:

| Pass | Depth | Normal | Slot 2 | Slot 3 | Output |
| --- | --- | --- | --- | --- | --- |
| `cacao_ao` | yes | yes | dummy | dummy | `raw` |
| `cacao_denoise` | yes | yes | `raw` | dummy | `denoised` |
| `cacao_upsample` | yes | yes | dummy | `denoised` | `final_output` |

Per view the pass owns three textures from Bevy's `TextureCache`, all
`R16Float` with `STORAGE_BINDING | TEXTURE_BINDING`:

* `raw` and `denoised` at `ao_size`, which is the viewport size or half of it
  rounded down, with a minimum of one texel in each axis;
* `final_output` at the full viewport size when `half_resolution` is set, and
  otherwise a clone of `denoised`. The full-resolution path therefore allocates
  two textures and the half-resolution path three.

`CacaoViewResources` holds those textures, both sizes, the half-resolution flag
and the uniform buffer. It is `pub(crate)`: unlike CORTAO's
`CortaoViewResources`, it is not part of the public API today. A downstream
crate cannot read the buffer directly and must go through the ambient bridge.
Making it public is a small change if a consumer needs it.

### Where the pass runs

The dispatch is in `CacaoSet`, configured into Bevy's `Core3d` schedule
**after** `Core3dSystems::Prepass` and **before** `Core3dSystems::MainPass`.
That ordering is the whole requirement. The pass reads the prepass depth and
normal textures. The occlusion has to be in Bevy's SSAO texture slot before
the PBR view bind group is built, because that is when the ambient term is bound.

Resource preparation follows Bevy's render-system split:

| System | Set | What it does |
| --- | --- | --- |
| `extract_cacao` | `ExtractSchedule` | Copies `Cacao` into `CacaoRenderSettings` for active `Camera3d` views with `Msaa::Off`; removes the settings and both resource components from cameras that dropped out, tracked in a `Local<Vec<Entity>>`. |
| `prepare_cacao_resources` | `PrepareResources` | Fetches the three textures, builds the uniform, inserts `CacaoViewResources`. |
| `prepare_cacao_bind_groups` | `PrepareBindGroups` | Builds the three bind groups from `ViewPrepassTextures`, inserting `CacaoBindGroups`. |
| `cacao_dispatch` | `Core3d` / `CacaoSet` | Records the passes under a `cacao` diagnostic span. |

Two details are worth knowing because they explain behaviour that looks odd
otherwise:

* The uniform carries a `frame` counter incremented once per
  `prepare_cacao_resources` run and passed into the per-pixel rotation hash. The
  noise pattern therefore changes every frame. That is what a temporal filter is
  for, and it is why a still frame with anti-aliasing off looks grainy.
* `strength` and `radius` are sanitised at extract time: `radius.max(0.01)` and
  `strength.clamp(0.0, 1.0)`, so a bad value in a settings panel cannot produce
  a zero radius or an inverted occlusion.

### The uniform

```text
inv_projection        inverse of the camera's clip-from-view matrix
view_from_world       inverse of world_from_view, so world normals become view normals
full_resolution       viewport size in physical pixels
ao_resolution         AO size (full or half)
radius                world-space radius, metres
strength              0..1
proj_scale            clip.y_axis.y * viewport_height * 0.5
bias                  0.0, fixed in this port
denoise_depth_scale   1 / max(radius * 0.15, 0.01)
quality               0..3 for Low..Ultra
half_res              0 or 1
is_perspective        1 when clip.w_axis.w == 0
frame                 increments every frame
```

## The shader

### Depth and normals

Both helpers read through `textureLoad` after clamping the coordinate to the
texture, so no sampler and no filtering enters the AO path.

`load_view_pos` reconstructs view-space position from reverse-Z depth:

```wgsl
let depth = textureLoad(depth_tex, c, 0);
if (depth <= 0.0) { return vec4<f32>(0.0, 0.0, 0.0, -1.0); }
let uv  = (vec2<f32>(c) + 0.5) / vec2<f32>(size);
let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
let view = params.inv_projection * vec4<f32>(ndc, depth, 1.0);
return vec4<f32>(view.xyz / view.w, 1.0);
```

The `Y` flip is not optional: Bevy's NDC is Y-up and the texture is Y-down. A
depth of zero means the far plane and returns `w = -1`, a sentinel every caller
tests for to skip sky pixels. Because the unprojection goes through the inverse
projection matrix rather than a closed-form expression, orthographic cameras
work with the same code. `is_perspective` is decided once, on the CPU, from
`clip.w_axis.w == 0`.

`load_view_normal` decodes the normal prepass, which stores world-space normals
in `[0, 1]`, and rotates them into view space with `view_from_world`. A
degenerate normal falls back to `+Z`. Using the prepass normal rather than
rebuilding one from depth, as HBAO does, keeps CACAO consistent with CORTAO and
Bevy VBAO, which also read the normal prepass. The cost is that a normal map can
tilt the tangent plane and make a flat wall occlude itself where the map
disagrees with the geometry.

### Radius and step placement

```wgsl
fn pixel_radius(center_z: f32) -> f32 {
    var world_to_pixel: f32;
    if (params.is_perspective != 0u) {
        world_to_pixel = params.proj_scale / max(abs(center_z), 1e-3);
    } else {
        world_to_pixel = params.proj_scale;
    }
    let max_radius = f32(params.full_resolution.y) * 0.25;
    return clamp(params.radius * world_to_pixel, 2.0, max_radius);
}
```

The world-space radius is projected to pixels at the centre pixel's depth, then
clamped to at least 2 pixels and at most a quarter of the viewport height. The
lower clamp keeps the kernel from collapsing on distant geometry. The upper one
stops a wall a few centimetres from the near plane from producing a
kernel that covers the screen and costs a full slice budget for nothing.

Along a slice, steps are placed by

```wgsl
let t = (f32(step_index) + start_jitter) / f32(step_count);
let distance_px = max_px * t * t;
```

`t` is normalised over the slice and squared. The last step sits at the edge
of the radius, while steps 1 to 4 all sit inside the first quarter of it. The
per-pixel `start_jitter` offsets the whole ladder, which breaks up the rings that
a fixed ladder produces around the centre pixel.

### Slices and the horizon

```wgsl
let angle = rotation + f32(slice_index) * PI / f32(slice_count);
let direction = vec2<f32>(cos(angle), sin(angle));
```

Slices are evenly distributed over the half turn, offset by a per-pixel
`rotation` from `hash12` that also mixes in `frame * 37` and `frame * 17`.
Because the slices cover a half turn rather than a full circle (the horizon in
the opposite direction is the same geometry), four slices at High cover the
visible hemisphere with 45-degree gaps.

Per sample, the contribution is the cosine of the angle between the sample
direction and the centre normal:

```wgsl
let cosine = dot(delta / distance, n);
if (cosine > 0.0) {
    let falloff = 1.0 - t;
    slice_horizon = max(slice_horizon, cosine * falloff);
}
```

`cosine > 0` rejects geometry behind the tangent plane, so a surface never
occludes itself. Distance is rejected outside `[1e-4, 2 * radius]`, which throws
away the sample's own texel and anything from a different depth regime. The
`1 - t` falloff does the same job as a world-space falloff curve: an occluder at
the edge of the radius counts less than one next to the pixel. It also removes
the discontinuity at the radius boundary that a hard cut would leave.

The slice value is a maximum, not a sum: a slice reports its highest horizon, so
a wall and the object behind it do not both contribute. Occlusion is the mean
over the slices:

```wgsl
let normalized = occlusion / f32(slice_count);
let ao = clamp(1.0 - normalized * params.strength * 1.5 + params.bias, 0.0, 1.0);
```

The `1.5` is a fixed gain that maps the observed horizon range onto a useful
`[0, 1]` occlusion. It is part of this port's tuning, not of the reference
formulation. It is why `strength: 1.0` is not "physically correct"
the way CORTAO's `strength: 1.0` is. `bias` exists in the uniform and is
always `0.0`; `Cacao` does not expose it.

### Denoise

The raw buffer is sparse by design (32 samples per pixel at High, 8 per
full-resolution pixel at half resolution). The denoise therefore runs over a
5x5 window at AO resolution and weights each neighbour by normal agreement,
depth agreement and distance:

```wgsl
let normal_weight = max(dot(n, sample_n), 0.0);
if (normal_weight < 0.75) { continue; }
let depth_weight  = exp(-abs(sample.z - center.z) * params.denoise_depth_scale);
let spatial_weight = 1.0 / (1.0 + f32(x * x + y * y));
```

`dot < 0.75` rejects neighbours more than about 41 degrees apart, so a crease or
a silhouette stays sharp instead of being averaged across. The depth weight
falls to `1/e` over `0.15 * radius` (11 cm at the default 0.75 m radius). That
is wide enough to blend a ledge and narrow enough not to pull in the wall behind
it. The `select` that falls back to `1.0` when the weight sum is zero is
defensive. The centre pixel is always in the kernel, with a normal weight of 1
and a depth weight of 1, so the sum cannot reach zero.

The kernel is a single pass, not separable (HBAO's blur is separable and
therefore cheaper). Each of the 25 taps does three texture reads: depth and
normal at full resolution, the raw AO value at AO resolution. At half resolution
the window covers a 10-pixel footprint of the full-resolution image, which is
part of why the half-resolution path is not four times cheaper.

### Upsample

The last pass runs only with `half_resolution`, over the full viewport:

```wgsl
let source = (vec2<f32>(coord) + 0.5) * 0.5;
let base = vec2<i32>(floor(source));
let fraction = fract(source);

let weight = bilinear * normal_weight * depth_weight;
sum += textureLoad(filtered_tex, c, 0).r * weight;
```

Each of the four half-resolution texels is weighted by its bilinear weight times
the same normal and depth terms as the denoise, then the sum is normalised.
Unlike the denoise this kernel does not reject on the normal: the `max(dot, 0)`
is the whole normal term. A silhouette is therefore sharpened rather than cut:
the far side of an edge gets a small weight instead of none. Coordinates are
clamped at the AO buffer edge. Each output pixel does twelve texture reads,
eight of them full-resolution depth and normal. That is the fixed cost of the
half-resolution path, whatever the quality preset.

## Quality and resolution

| Preset | Slices | Steps | Samples per pixel | At half resolution, per full-resolution pixel |
| --- | ---: | ---: | ---: | ---: |
| Low | 2 | 4 | 8 | 2.0 |
| Medium | 3 | 6 | 18 | 4.5 |
| High (default) | 4 | 8 | 32 | 8.0 |
| Ultra | 6 | 13 | 78 | 19.5 |

The tables in `CacaoQuality` and the `switch` in `slice_and_step_counts` hold
the same numbers. A unit test, `quality_tables_are_monotonic`, asserts that the
tables in `CacaoQuality` grow with quality. No test compares them with the
shader's `switch`. The preset is a runtime uniform, not a shader
permutation: one pipeline serves all four. The branch is uniform across a
workgroup, so the divergence cost is nil. The pipeline cache holds three
pipelines, one per entry point, rather than one per entry point and preset.

`half_resolution` defaults to `true` in both `Cacao` and `RenderFeatures`. It
trades the AO and denoise dispatches for a quarter of their pixels and pays for
it with the upsample pass. The saving is therefore real but well short of 4x. The
quality cost is concentrated on silhouettes and thin geometry, where one
half-resolution texel covers four full-resolution ones.

## The ambient-only bridge

Bevy's PBR shader reads AO from a view-level texture when a
`ScreenSpaceAmbientOcclusion` component is present. The bridge in
`crates/bevy_render_targets/src/ao.rs` keeps the component's binding alive and
puts the technique's own texture in the slot.

CACAO needs no unpack pass. CORTAO packs occlusion and a bent normal into
`R32Uint` and therefore needs a compute pass to unpack into a float texture.
CACAO writes `R16Float` already. As with HBAO,
`prepare_cacao_ambient_bridge` assigns `final_output` to
`ScreenSpaceAmbientOcclusionResources::screen_space_ambient_occlusion_texture`
and nothing else:

```rust
for (resources, mut ssao, _) in &mut views {
    ssao.screen_space_ambient_occlusion_texture = resources.final_output.clone();
}
```

Two supporting pieces make that assignment safe:

* `disable_builtin_ssao` is an exclusive system that removes `SsaoPipelineId`
  from every bridged view, so Bevy's own SSAO dispatch is skipped for the frame.
  It has to be exclusive: `Commands` are flushed at the end of `Render`, which is
  after `Core3d`, and a deferred removal would arrive a frame late.
* `sync_ao_technique` keeps the `ScreenSpaceAmbientOcclusion` component present
  but forces its `quality_level` to `Low`, so the component exists for the
  binding while its preparation work stays minimal.

`prepare_cacao_ambient_bridge` runs in `PrepareBindGroups` **before**
`bevy::pbr::prepare_mesh_view_bind_groups`, because the mesh view bind group
captures the texture handle. `disable_builtin_ssao` runs in the same set, and
`sync_ao_technique` in `Update`. The bridge runs no dispatch for CACAO: the AO
pass itself writes the texture the PBR pass reads.

Occlusion therefore multiplies ambient light only. Direct
light, emissive surfaces and the sky where nothing occludes it are untouched, and
the result is physically the right place for AO to sit. It also means CACAO and
CORTAO are directly comparable in the Bistro benchmark, and their numbers in the
tables below are for the same ambient-only path.

## Configuration

```rust
Cacao {
    radius: 0.75,
    strength: 1.0,
    quality: CacaoQuality::High,
    half_resolution: true,
    enabled: true,
}
```

| Field | Meaning |
| --- | --- |
| `radius` | World-space sampling radius in metres. Sanitised to at least `0.01`. The Bistro demo and HBAO both use `0.75`. |
| `strength` | Occlusion strength in `[0, 1]`, clamped at extract time. `1.0` is the technique as tuned; `0.0` disables the effect without removing the pass. `Cacao` has no `bias` field, so the fixed `1.5` gain is not adjustable. |
| `quality` | `Low`, `Medium`, `High` or `Ultra`, see the table above. `High` is the default. |
| `half_resolution` | Trace and denoise one pixel in four, then upsample. Default `true`. |
| `enabled` | Lets the selector switch the pass off while keeping the settings on the camera. `sync_ao_technique` sets it to `false` when another technique is selected. |

The selector also gates on capability: `ao_cacao` defaults to
`cfg!(not(target_arch = "wasm32"))` and is cleared if the adapter's `R16Float`
format does not allow `STORAGE_BINDING`. If CACAO is selected where it cannot
run, the camera falls back to Bevy VBAO and then to Off. `RenderFeatures::ao`
is rewritten to the technique that ran.

## Differences from FidelityFX CACAO

Being explicit about these keeps the measurements interpretable:

* **Not a line-for-line port.** The adaptive schedule, the denoise structure and
  the half-resolution upsample follow the reference; the integration, the
  constants and the packing do not.
* **No bit-packed inputs or outputs.** The reference packs normals and depth to
  save bandwidth. This port reads Bevy's existing prepass normal texture and the
  depth texture directly and writes `R16Float`, so it cannot reuse the
  reference's bandwidth figures.
* **Single channel, no bent normals.** There is nothing here for specular
  occlusion or for a directional ambient term.
* **No temporal accumulation.** The noise is decorrelated per frame by the
  rotation hash and left to TAA or an upscaler. A still frame with anti-aliasing
  off shows the sampling pattern.
* **Runtime quality switch.** Quality is a uniform, not a shader permutation, so
  one pipeline covers all four presets and the branch is uniform across a
  workgroup.
* **One denoise, not a chain.** A fixed 5x5 joint bilateral pass with fixed
  weights: no separate edge-aware pre-pass, no history rejection, no
  radius-adaptive kernel.
* **Full-resolution output only.** The upsample targets the viewport, not a
  lower internal resolution feeding an upscaler.

## Measured

### Against ray-traced occlusion

The Bistro demo can trace ambient occlusion against the scene's triangles
(`BISTRO_AO_REFERENCE=1`, see [bistro.md](bistro.md)): cosine-weighted rays as
long as the AO radius, with cut-out foliage tested against its alpha. The picture
lit with that occlusion is the reference. The numbers below are each technique's
picture brightness relative to it, in regions of two views (1600x900, 0.75 m
radius, 2026-12-06). `1.000` is the reference; below it is too dark, above it too
light.

| Region | No AO | CACAO | CORTAO, slope 2 |
| --- | ---: | ---: | ---: |
| Terrace: hedge | 1.307 | 1.079 | 0.929 |
| Terrace: second hedge | 1.290 | 1.120 | 0.963 |
| Terrace: tree | 1.186 | 1.065 | 1.005 |
| Terrace: wall | 1.188 | 1.036 | 0.985 |
| Terrace: doorway | 1.232 | 1.110 | 1.041 |
| Courtyard: hedge | 1.241 | 1.079 | 0.981 |
| Courtyard: trees | 1.160 | 1.058 | 1.025 |
| Courtyard: shop front | 1.066 | 0.998 | 1.018 |
| Courtyard: wall | 1.168 | 0.985 | 1.024 |
| Courtyard: street | 1.022 | 0.974 | 1.003 |
| Sum of the differences, 16 regions | n/a | 0.64 | 0.35 |
| Largest difference | n/a | 12% | 7% |

The region counts in the sum rows are the source tables'; not every measured
region has a row of its own here.

CACAO sits between no AO and the traced reference nearly everywhere. It is
the lightest-handed of the measured techniques on foliage: the hedges, where
CORTAO at slope 2 is 2 to 7% too dark, are 8 to 12% too light under CACAO. It is
the opposite failure. The sum of the differences over the 16 regions is 0.64,
against 0.48 for Bevy VBAO and 0.35 for CORTAO at slope 2. It is the least
accurate of the three measured here. Its errors are concentrated where the
adaptive schedule puts few samples: thin, high-frequency geometry at the edge of
the radius.

The second view alone, with every technique at half resolution
(RX 6850M XT, Vulkan, Courtyard camera, 2026-12-06):

| Region | No AO | CACAO | CORTAO |
| --- | ---: | ---: | ---: |
| Hedge | 1.234 | 1.070 | 0.985 |
| Second hedge | 1.070 | 1.028 | 1.007 |
| Trees | 1.091, 1.092 | 1.034, 1.029 | 1.007, 1.022 |
| Wall | 1.070 | 0.996 | 1.022 |
| Shop front | 1.057 | 1.018 | 1.019 |
| Street | 1.024 | 0.933 | 1.008 |
| Kerb | 1.073 | 0.944 | 1.027 |
| Sum of the differences, 9 regions | 0.72 | 0.31 | 0.13 |

Here the split is clear: CACAO is too light on the hedge and too dark on the
street and the kerb, by 5 to 7%. It is the same mix of errors as the first
table, in the same directions. It is not a strength error that a single multiplier would
fix, since the two directions disagree.

### GPU time

Whole technique, Terrace camera, 1600x900, development build, CACAO at half
resolution, from the Vulkan timing table in
[perf-baseline-2026-12-05.md](perf-baseline-2026-12-05.md). Half resolution was
the demo's default when this was measured. The demo now runs CACAO at full
resolution unless `BISTRO_CACAO_HALF=1` is set.

| GPU | CACAO | CORTAO, half | Bevy VBAO |
| --- | ---: | ---: | ---: |
| Intel Iris Xe | 2.74 ms | 2.33 ms | 3.45 ms |
| AMD RX 6850M XT | 0.58 ms | 0.30 ms | 0.45 ms |

On the Courtyard camera over DX12, the RX 6850M XT spends 0.91 ms in the `cacao`
span, against 1.54 ms for Bevy VBAO in the same view. CACAO is the cheaper of the
two there. In the Terrace view above VBAO is cheaper, so the ordering depends on
the view as well as the API. On the Courtyard view VBAO also lengthens the opaque
pass by 0.8 ms, so the frame-rate gap is wider than the pass times suggest. The
frame rates are 64.2 FPS with CACAO, 62.2 with VBAO and 71.3 with no AO.

Points to keep in mind when comparing these numbers:

* The Vulkan timings come from a build the support matrix still lists as
  **pending** for CACAO, so treat them as indicative rather than validated
  figures.
* The span covers all three dispatches on the half-resolution path. The upsample
  targets the full viewport and does twelve texture reads per pixel, so the
  cost does not fall by four when `half_resolution` is set.
* The denoise's 25 taps each read depth and normal at full resolution and the AO
  value at AO resolution, so its cost is closer to a full-resolution pass than
  its AO-resolution dispatch suggests.

### Frame rate

Benchmark cells from [perf-baseline-2026-12-05.md](perf-baseline-2026-12-05.md),
AO on against AO off, same camera and settings:

| GPU | Backend | No AO | CACAO | Cost |
| --- | --- | ---: | ---: | ---: |
| Intel Iris Xe | Vulkan | 22.3 | 19.8 | -11% |
| Intel Iris Xe | DX12 | 16.4 | 15.2 | -7% |
| NVIDIA RTX 3050 Ti | Vulkan | 47.8 | 42.9 | -10% |
| Apple A18 Pro | Metal | 21.2 | 15.4 | -27% |

The A18 Pro is the outlier: AO is expensive on that GPU in general (Bevy VBAO
costs 25%, CORTAO 38%), and CACAO is no exception at 27%. On the x86 parts it is
slightly ahead of Bevy VBAO and ahead of CORTAO in the benchmark's default
configuration, on both Vulkan and DX12.

## Platform support

Per the [support matrix](support_matrix.md):

| Platform | Status |
| --- | --- |
| Windows DX12 | Smoke-tested on AMD, Intel and NVIDIA. |
| Windows Vulkan | Implemented; the matrix marks it **pending**, so no validation claim is made here even though timing runs exist. |
| macOS Metal | The platform matrix's Metal column reads validated on the A18 Pro (MacBook Neo, macOS 27.0.1, 2026-12-05), the benchmark having rendered every AO technique. The per-technique table still lists only the DX12 smoke tests, so read the Metal entry as benchmark evidence rather than a dedicated CACAO validation. |
| Linux Vulkan | Planned; not run. |
| WebGPU | Not offered: `ao_cacao` is false on `wasm32`, and the platform matrix lists it `n/a`. |
| WebGL2 | Not possible; the technique is compute-only. |

Two constraints are structural rather than platform-specific:

* **MSAA must be off.** The shader samples single-sample depth and normal
  buffers. `Cacao` declares `#[require(Msaa = Msaa::Off)]`, and `extract_cacao`
  skips any camera that still has MSAA on. A misconfigured camera therefore
  renders without AO rather than with a mismatched buffer.
* **The adapter must support `R16Float` as a storage format.** If it does not,
  `RenderExtrasPlugin::finish` clears `ao_cacao` and the selector falls back.

One history item belongs here because it is the only GPU-level failure CACAO has
been implicated in. On 2026-12-04, Intel driver `32.0.101.7095` lost the device
(`igfxn`, event 4101) about 11 seconds into CACAO with WGSL FSR 3.1 on DX12.
Bistro frames in that build took 200+ ms. After the texture-mip and
bindless fixes of 2026-12-05 the same driver ran CACAO alone and CACAO with FSR
3.1 for a minute at a time on the full scene with no reset. The guard that had
blocked FSR and DLSS on Intel DX12 is now off by default and can be re-armed with
`BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS=1`. The hang has not been seen
in any run since.

## When to choose it

CACAO is the middle-cost option among the horizon-based techniques here, and the
one that needs no inputs beyond the two prepasses. Against the other options:

* Choose **CORTAO** when accuracy against ray-traced occlusion matters most, or
  when a bent normal is useful. It is closer to the reference on solid geometry
  and on foliage at slope 2. It is also cheaper at half resolution in both
  timing tables (0.30 against 0.58 ms on the RX 6850M XT).
* Choose **Bevy VBAO** when you want something that looks clean with no temporal
  filter. It is smoother out of the box, and it costs more than CACAO on
  AMD DX12 (1.54 against 0.91 ms).
* Choose **HBAO** when its 2008 formulation and a normal rebuilt from depth suit
  the scene. It is cheaper still at half resolution (0.46 ms in the Courtyard
  view) and needs no normal prepass.
* Choose **CACAO** when you want a middle ground that is stable at half
  resolution and cheaper than VBAO on AMD DX12. It shares the ambient-only
  bridge with the others, so it can be swapped in at runtime. Its weakness is
  that it under-occludes foliage and over-occludes open ground, which reads as a
  slightly flatter, softer image than CORTAO's.

## Licence

MIT, as the rest of the workspace. AMD's FidelityFX CACAO is distributed under
the MIT licence as part of the FidelityFX SDK. The shader here is written against
the technique rather than derived from AMD's source, and no AMD code, shader or
binary is vendored. See [../LICENSE](../LICENSE).
