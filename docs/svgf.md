# SVGF, the cross-vendor Solari denoiser

Status: **December 2026**, Bevy 0.20.1 / wgpu 30. Two files:
`crates/bevy_render_targets/src/solari_svgf.rs` and
`crates/bevy_render_targets/src/shaders/solari_svgf.wgsl`. For the choice
between denoisers, and for ReSTIR, see
[solari-denoising.md](solari-denoising.md).

SVGF is this workspace's own denoiser for Solari's raytraced lighting: five
compute dispatches of plain WGSL, no vendor SDK and no vendor runtime. It is
the one denoiser that runs wherever Solari runs: it has been seen on the RX
6850M XT and the RTX 3050 Ti with Vulkan and on the A18 Pro with Metal. DLSS
Ray Reconstruction needs an RTX GPU, and the MetalFX denoised scaler needs
macOS 26 on Apple silicon.

It is a filter, not an upscaler. It works at the resolution Solari rendered at,
and the camera's own upscaler or TAA follows it exactly as it would without a
denoiser.

## The idea

Solari writes one lit colour per pixel: scene colour times light, plus
emissive, as noisy as a few rays per pixel make it. The filter divides the
surface colour out, averages the light over the frames a surface stays in view
and then over its neighbours, and multiplies the colour back in. Textures,
decals and albedo detail stay as sharp as Solari made them, because only the
light is blurred.

Diffuse and specular light are one signal here. A mirror keeps its noise for
longer and its reflection smears while it moves. Splitting the two would need
Solari to output them apart, which it does not. That is the filter's main
weakness against the vendor denoisers, and it is why NRD is listed as a
possible opt-in in [solari-denoising.md](solari-denoising.md). NRD is not
built.

## Where it sits in the frame

| Step | System | Schedule | What happens |
| --- | --- | --- | --- |
| Marker | `sync_svgf` | `Update`, after `denoiser::sync_denoiser_reasons` | `SolariSvgf` is kept on the cameras whose `active_solari_denoiser` is `Svgf`, and taken off the rest |
| Resources | `prepare_svgf` | `Render`, `PrepareResources` | Pipelines on first use; one set of textures and a 96-byte uniform per view; the ping-pong index flips |
| Passes | `denoise` | `Core3d`, `Core3dSystems::MainPass`, after `main_opaque_pass_3d`, before `main_transmissive_pass_3d` and `main_transparent_pass_3d` | Five dispatches in two compute passes |

The placement decides what is filtered. The opaque pass leaves the picture to
filter, so what is seen *through* a window is denoised. The window itself,
drawn with the transmissive and transparent passes, is not.

`denoise` returns without touching the frame if any of its inputs is missing
or of the wrong kind:

- no deferred G-buffer, depth-only or motion-vector prepass texture on the view;
- a prepass smaller than the filter's own textures (the first frame of a
  resize);
- a view target that is not `Rgba16Float`, which is what Solari writes and the
  only format the shader declares.

The shader is one module with five entry points. Each pipeline is created
with `layout: None`, so wgpu derives a bind group layout from the bindings that
entry point uses. The temporal pipeline therefore has the G-buffer,
depth, motion vectors and the picture. The filter pipelines have the two
textures they read and one they write, and the last adds the uniform, the
G-buffer and the depth again for the resolve.
The pipelines are built once, in `prepare_svgf`, by the first camera that wants
them. The bind groups are built afresh each frame in `denoise`, because they
point at the textures the ping-pong chose for that frame.

## The uniform

`Denoise` in the shader is 96 bytes, written every frame by `prepare_svgf`:

| Offset | Field | Taken from |
| --- | --- | --- |
| 0 | `world_from_clip` (`mat4x4<f32>`) | `view.world_from_view * view.clip_from_view.inverse()` |
| 64 | `camera_position` (`vec3<f32>`) | `view.world_from_view.translation()` |
| 76 | `exposure` (`f32`) | `ExtractedCamera::exposure` |
| 80 | `size` (`vec2<f32>`) | the viewport, or `MainPassResolutionOverride` when an upscaler renders into a corner |
| 88 | `reset` (`f32`) | `1.0` on a view's first frame and after a resize |

The shader rebuilds a pixel's world position as
`world_from_clip * vec4(ndc, depth, 1)`, which uses the depth buffer value as
the clip-space z; that holds for Bevy's reverse-Z convention. The camera
position gives the vector from the surface to the camera. Its length is the
distance every later test compares, and its direction goes into the specular
part of the albedo.

A unit test, `the_uniform_is_laid_out_as_the_shader_reads_it`, reads back the
bytes the Rust side writes at these offsets. It does not read the shader's
struct.

## The passes

The order below is the order the entry points are dispatched in: `temporal`,
then `a_trous_1`, `a_trous_2`, `a_trous_4`, `a_trous_8_and_resolve`. The
temporal dispatch is a compute pass of its own. The four filter dispatches
share a second one, because the last of them writes the view target that the
temporal dispatch reads. Every dispatch covers the render resolution in 8x8
workgroups.

### 1. `temporal`: surface colour out, light in

Inputs are the G-buffer, depth, motion vectors, Solari's picture, and the other
half of each of the two history textures. Outputs are this frame's surface and
light, plus the first filter texture.

Per pixel:

1. **Sky.** `depth == 0` writes zeros to the surface, light and filter textures
   and leaves the picture as Solari wrote it. A sky pixel has nothing to
   denoise and nothing for a later frame to gather.
2. **Surface.** The G-buffer gives the normal (24-bit octahedral, in
   `gpixel.a`), the base colour and roughness (`gpixel.r`, the colour raised to
   2.2 and the roughness squared), reflectance and metallic (`gpixel.b`), and
   emissive (`gpixel.g`, `rgb9e5`). The albedo is the base colour with the
   metallic part removed, plus the specular a uniform environment would return
   for that F0 and roughness (Unreal's mobile environment BRDF, the one Solari
   uses). It is floored at 0.03 so the division below cannot blow up.
3. **Light.** `light = max(picture - emissive, 0) / albedo`. A value that is
   not a number, or has no end to it, becomes zero. A luminance above 128
   (`MAX_LUMINANCE`) is scaled down to 128: one lucky ray that would take
   seconds to average away otherwise.
4. **Reprojection.** The motion vector takes the pixel to last frame's
   position, and the four texels around that point are read with bilinear
   weights. A tap counts only if last frame's surface there has a distance and
   is on the same surface: within 10% of this pixel's distance, and a normal
   within `acos(0.9)`, about 26 degrees.
5. **Blend.** The gathered frames and light are normalised by their weights;
   `history = min(frames / weight, 31)` and the new sample enters with weight
   `1 / (history + 1)`. The mean of the squared luminance is blended the same
   way, alongside the mean light.
6. **Variance.** `variance = max(mean_square - mean_luminance^2, 0)`. While
   fewer than four frames have been gathered, the shader applies a floor of
   `16 / history`. Pixels that have only just come into view are therefore
   treated as uncertain and smoothed rather than trusted.

It writes three texels: the surface (octahedral normal, distance, frames
gathered), the light (mean light, mean of the squared luminance), and the
first filter texture (mean light, variance).

### 2 to 4. `a_trous_1`, `a_trous_2`, `a_trous_4`

Each of these passes is the same function, `a_trous`, with the tap spacing as
its only argument. It is a 5x5 kernel whose taps are 1, 2, 4 and then 8 pixels
apart, which together reach 30 pixels. The weights are the B3-spline coefficients
0.375, 0.25 and 0.0625, two-dimensionally, so the centre tap alone carries 14%
of the sum and a corner tap 0.4%.

A neighbour is weighted by three terms, each of which falls away across an
edge:

| Term | Form | Separates |
| --- | --- | --- |
| Same normal | `pow(dot(n_a, n_b), 64)` | surfaces facing differently |
| Same plane | `exp(-\|dz\| / (slope * \|offset\| + 1e-3 * z))` | surfaces at a different depth, after allowing for the surface's own slope |
| Same light | `exp(-\|lum_a - lum_b\| / (4 * sqrt(spread) + 1e-4))` | a neighbour whose light is not this pixel's light |

`slope` is the smaller of the two one-pixel depth differences on each axis,
and the larger of the two axes. Taking the smaller difference on each axis
keeps the near side of a silhouette from being read as a slope. `spread` is
the variance of the 3x3 pixels around the centre, Gaussian-weighted, not the
centre's own. A pixel whose samples all came back black is not certain of
being black while its neighbours flicker. The luminance term is an exponential
falloff scaled by `SIGMA_LUMINANCE` = 4 times the square root of that variance.
A neighbour four standard deviations away therefore still counts about a third
as much as one that matches exactly.

Variance is combined as `sum(w^2 * variance) / total^2`, which is the variance
of the weighted sum and not of the weights. The filter's own confidence falls
as it averages more, and the next pass knows it.

Sky pixels return their centre tap unchanged, and taps on sky are skipped, so
no light is pulled in from outside the geometry.

### 5. `a_trous_8_and_resolve`: the picture back

The last pass does the same filter at 8 pixels and then puts the colour back:
`light * albedo + emissive`, written to the view target with alpha 1. The
surface is resolved a second time from the G-buffer, because the first pass's
albedo is not kept. Sky pixels are not written at all.

## What is kept between frames

Three pairs of `Rgba16Float` textures at render resolution, ping-ponged by one
index, plus the uniform buffer:

| Pair | Contents |
| --- | --- |
| `surface` | octahedral normal `xy`, distance `z`, frames gathered `w` |
| `light` | mean light `rgb`, mean of the squared luminance `a` |
| `filter` | light `rgb`, variance `a`; the a-trous passes read one and write the other |

Six textures of 8 bytes a texel is 69 MB at 1600x900. It is the whole of the
filter's memory, and it shrinks with the render resolution when an upscaler is
in front of it.

## History and reset

The two copies of each texture are swapped every frame in `prepare_svgf`, so a
pass reads last frame's result and writes this frame's without ever aliasing.

`reset` is a flag in the uniform, not a clear. It is set only when a view's
state is rebuilt: a view with no state yet, or one whose size has changed. The
textures are made afresh then, so nothing stale can be read either way. The
shader reads the history taps only while `reset < 0.5`, so a reset frame
starts at `history = 1`.

There is no reset on a camera cut. Disocclusion is caught per pixel by the
distance and normal tests, which is enough to stop ghosting. A cut costs a few
frames of blur where the old and new views disagree, and a pixel that has never
been seen before is smoothed because of the variance floor.

The history is capped at 32 frames (`MAX_HISTORY`). The newest sample never
weighs less than 1/32, so a light that changes is followed within about 32
frames. A pixel that has been still for minutes still responds to change.

## The exposure input

Solari multiplies its own output by the view's exposure before it writes it,
and the values it leaves in the deferred G-buffer are material data, before
exposure. The filter therefore scales the G-buffer's emissive by the camera's
exposure before subtracting it from the picture:

```wgsl
out.emissive = rgb9e5_to_vec3(gpixel.g) * denoise.exposure;
```

That multiply is the only place exposure enters. Everything after it (the
division by albedo, the history, the a-trous passes, the multiplication back in)
stays in the units Solari wrote. The filter never re-exposes or
renormalises the light. Two things follow from where exposure sits:

- Each frame's light is stored in the exposure of the frame that gathered it.
  With auto exposure on, a change of exposure is blended through the history
  the same way a change of light is, so it lags by up to the history length.
- Emissive is taken off before filtering and added back after, so a lamp's own
  surface is not blurred with the light it casts. The value comes from the
  G-buffer rather than from the picture, which is why it has to be brought into
  the picture's exposure at all.

`ExtractedCamera::exposure` is Bevy's `Exposure::exposure()` multiplier, so it
is read fresh every frame from `prepare_svgf`.

## Settings

There is no tuning on the camera. The filter is a fixed pipeline with a fixed
set of constants; the only choice is whether it runs:

```rust
RenderFeatures {
    solari_denoiser: SolariDenoiser::Svgf,
    ..
}
```

| Where | What |
| --- | --- |
| `RenderFeatures::solari_denoiser` | `SolariDenoiser::Svgf`, shown as `SVGF`, named `svgf` (`from_name` also takes `atrous`, `a-trous` and `wgsl`) |
| Demo | `BRT_SOLARI_DENOISER=svgf`; the benchmark line reports `solari_denoiser` and `solari_denoiser_running` |
| Application lock | `RenderTargetPolicy` locks `RenderTarget::Denoiser(SolariDenoiser::Svgf)`, name `svgf`; a locked filter reports "disabled by the application" |
| ReSTIR | `SolariDenoiser::default_restir()` is `false` for `Svgf`, because stills are as clean without it and it costs 63 ms a frame on the RX 6850M XT |
| Upscaler | Left alone: `upscales()` is `false` and `effective_upscaler` returns the camera's own selection |
| Build | `#[cfg(feature = "solari")]`; without the feature the reason is "built without the `solari` feature" |
| Availability | `svgf_reason` reports only what stops Solari itself: "Solari does not run here: ..." |

The knobs that exist are constants at the top of the shader, and changing one
means editing WGSL and rebuilding:

| Constant | Value | Effect |
| --- | --- | --- |
| `MAX_HISTORY` | 32 | Frames a pixel gathers at most; more is smoother and slower to follow a light that changes |
| `MAX_LUMINANCE` | 128 | Fireflies above this, per unit of surface colour after exposure, are scaled down |
| `SIGMA_LUMINANCE` | 4 | How far a neighbour's luminance may be off, in standard deviations |
| `NORMAL_POWER` | 64 | How sharply the normal test separates surfaces |
| n/a | 8x8x1 | Workgroup size, shared by all five entry points |
| n/a | 1, 2, 4, 8 | Tap spacing of the four filter levels, and their names |
| n/a | 0.375, 0.25, 0.0625 | The B3-spline kernel |

The pass list is duplicated in Rust (`FILTER_PASSES`) because pipelines are
built per entry point. A test, `the_denoiser_shader_parses_and_validates`,
asserts that every name in it is an entry point of the shader, and that the
WGSL validates under naga with all capabilities.

One setting of Solari's interacts with the filter. Without ReSTIR, `solari.rs`
asks Solari for 32 direct light samples a pixel (`primary_di_samples`). With
hundreds of lamps in a large test scene (since removed), 8 rarely included the
sun. Sunlit ground got one very bright sample every twenty-odd frames, which
the filter showed as speckles.
The 32 cost no rays and 0.3 FPS on the RX 6850M XT.

## Cost

| GPU | API | View | Denoiser off | SVGF | SVGF at night |
| --- | --- | --- | ---: | ---: | ---: |
| RTX 3050 Ti, 4 GB | Vulkan | a still view of that scene, full resolution | 32.3 FPS | 26.9 FPS | 16.8 FPS |
| RX 6850M XT, 12 GB | Vulkan | a still view of that scene, full resolution | 21.9 FPS | 21.5 FPS | 22.1 FPS |

That is 6 ms a frame on the RTX 3050 Ti and under 1 ms on the RX 6850M XT, at
1600x900, for the five dispatches and 69 MB of textures. The denoiser-off and
SVGF columns are both with ReSTIR off, so the like-for-like pairs are 32.3
against 26.9 and 21.9 against 21.5. The night row has ReSTIR on and night
lighting, so it compares with nothing but itself. ReSTIR's own cost with SVGF
is 63 ms a frame on the RX 6850M XT (21.5 to 9.1 FPS). On the RTX 3050 Ti the
comparison with SVGF on was not measured cleanly, and only the night row,
16.8 FPS, has ReSTIR on.

In motion, that scene's 51 s camera tour with its day and night cycle, ReSTIR off:

| GPU | API | Output | Upscaler after the filter | FPS | p95 frame |
| --- | --- | --- | --- | ---: | ---: |
| RX 6850M XT | Vulkan | 1600x900 | FSR 3.1 Quality | 38.2 | 33.3 ms |
| RTX 3050 Ti, build without `dlss` | Vulkan | 1600x900 | FSR 3.1 Quality | 38.4 | 29.5 ms |
| A18 Pro | Metal | 2816x1484 | MetalFX Performance | 6.9 | 167 ms |

Because the filter runs at render resolution, it gets cheaper with an upscaler
behind it. Still views on the same settings: 32.8 FPS on the RX 6850M XT with
FSR 3.1 Quality and 50.3 with FSR 1 Performance (both before the two changes
below). The RTX 3050 Ti makes 44.1 with DLSS Super Resolution at Performance,
against 42.2 for DLSS Ray Reconstruction at the same quality. The A18 Pro
makes 6.9 with MetalFX Performance, against 8.2 with no denoiser.

## Quality

Looked at on the RTX 3050 Ti and the RX 6850M XT, day and night, with and
without ReSTIR: free of grain. Without ReSTIR and without a denoiser the day
view is grain and too dark; with the filter it has the brightness of the Ray
Reconstruction picture. Against Ray Reconstruction it is a little softer in
contact shadows, and foliage keeps a trace of grain.

In motion, the tour comparison finds SVGF as clean without ReSTIR as with it,
with the same softness in foliage. With ReSTIR on, a lit wall shows a few
bright specks that the run without it does not have. That is why ReSTIR
defaults off for this denoiser.

Two changes came out of running behind upscalers and on the Mac, where the
first version left black speckles on sunlit ground:

- the variance of the 3x3 neighbourhood rather than the pixel's own, for the
  luminance term (this is what the SVGF paper does);
- 32 direct light samples while ReSTIR is off, so the sun is in the sample set
  far more often (see "Settings").

## Limits

- **One signal.** Diffuse and specular light are filtered together. Mirrors and
  polished metal keep their noise longer and smear while they move. Splitting
  them needs Solari to output them separately.
- **No upscaling.** It filters at the resolution it is given and leaves the
  upscaler to the camera. That is a virtue for a fallback and a cost for a slow
  GPU, where the vendor denoisers do both steps at once.
- **Order against the atmosphere.** `render_sky` is a private Bevy system, so
  whether aerial perspective is applied before or after the filter cannot be
  stated. Both orders give a correct picture; before is very slightly softer.
- **Glass.** Light seen through glass is denoised, firmly; the glass surface
  itself, drawn later, is untouched.
- **Camera cuts.** No reset, so a cut costs a few frames of blur where the old
  and new views disagree, rather than ghosting.
- **FSR 1 behind it.** FSR 1 is spatial, so after the filter nothing averages
  over time and a little grain stays in foliage.
- **Reflections in motion** were not judged on their own. The tour pictures
  show the softness and the specks described above; a mirror's reflection was
  not compared against Ray Reconstruction's.
- **Patent.** US 10,600,167 B2 ("Performing spatiotemporal filtering", NVIDIA,
  the SVGF authors, active, expiry estimated 2038) claims a temporal filter
  with back-projection and a same-surface check feeding later filters. The code
  here is written from the published papers and is ours, but the method is what
  that patent describes. A decision is owed before a release; the filter is one
  enum value and two files and can be left out of a build without touching
  anything else. It is on the list in
  [remaining-work.md](remaining-work.md).
- **Not run everywhere yet.** Seen on AMD and NVIDIA with Vulkan and on Apple
  with Metal, and on the RTX 4090 with Vulkan on 2026-12-09
  ([solari-denoising.md](solari-denoising.md), "Per machine"). The BC-250 has
  not been tried. DX12 has no Solari at all in wgpu 30, so there is nothing
  there for any denoiser to filter.

## Where it is written down

The three denoisers are compared in
[solari-denoising.md](solari-denoising.md), which also holds the ReSTIR
measurements and the per-machine table. `docs/support_matrix.md` carries a row for DLSS Ray Reconstruction as
a Solari denoiser and none yet for SVGF. The demo's controls and environment
variables are in [demo.md](demo.md).

## References

- Schied et al., "Spatiotemporal Variance-Guided Filtering", HPG 2017. The
  temporal pass, the variance estimate and the variance-guided luminance term
  are its method.
- Dammertz et al., "Edge-Avoiding A-Trous Wavelet Transform", HPG 2010. The
  filter's kernel and its increasing tap spacing are its method.
