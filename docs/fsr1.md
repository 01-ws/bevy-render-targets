# FSR 1

FSR 1 is the spatial upscaler of `bevy_upscalers`: AMD FidelityFX Super
Resolution 1, written in portable WGSL, MIT, with no AMD runtime and nothing to
ship. It is not a temporal upscaler in the FSR 3.1 sense. It anti-aliases the
jittered frame at the render resolution, reconstructs the output resolution from
that one frame with EASU, and sharpens it with RCAS.

That shape decides where it is useful. It costs far less than FSR 3.1: three
small compute passes, a short history of its own, no frame generation, and it
runs wherever wgpu compute runs. It is the fastest upscaler measured here on
Vulkan and Metal, and the only one whose Quality setting beats native on the
Apple A18 Pro. It is the choice on a GPU where a temporal technique costs more
than the lower render resolution saves. On DX12 it gains little; see
[Performance](#performance).

The implementation is `crates/bevy_upscalers/src/fsr1.rs` (pipelines, history,
recording) and `fsr1.wgsl` (the three passes), wired into the shared upscaler in
`crates/bevy_upscalers/src/upscaling.rs` as `Upscaler::Fsr1`. A camera selects it
with `Upscaling` and `Technique::Fsr1`. Availability and validation cells are in
[support_matrix.md](support_matrix.md). The numbers below were measured on a
large dense test scene that has since been removed from the project. The rest of the
upscaler set is in [upscalers.md](upscalers.md).

## Quick start

```rust
use bevy::prelude::*;
use bevy_upscalers::prelude::*;

fn main() {
    App::new()
        .add_plugins((FrameGenPlugin::default(), DefaultPlugins))
        .add_systems(Startup, setup)
        .run();
}

fn setup(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 2.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
        Msaa::Off,
        Upscaling {
            technique: Technique::Fsr1,
            quality: UpscalingQuality::Quality,
            sharpness: 0.0,
            reset: false,
        },
    ));
}
```

`Upscaling` brings `TemporalJitter`, `MipBias(0.0)`, `DepthPrepass`,
`MotionVectorPrepass` and `Hdr` with it. The camera must set `Msaa::Off` itself:
with MSAA on, `usable` warns once and the view renders at full resolution.
`FrameGenPlugin` goes before `DefaultPlugins`, as it does for every technique
here (DLSS on Vulkan needs the device created with extensions; FSR 1 does not
care).

## Where it sits

* It has no cargo feature. `mod fsr1` is compiled unconditionally, unlike `fsr`,
  `dlss`, `fsr4` and `xess`. `detect` sets `FrameGenSupport::fsr1` on every
  device that has `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`. Without that
  feature the crate reports every technique unavailable with that reason,
  FSR 1 included.
* `Technique::Auto` tries it last, after DLSS, FSR 4, XeSS, MetalFX and FSR 3.1
  (`choose` in `technique.rs`), because it is the only spatial one.
* It generates no frames. `FrameGenSupport::max_multiplier` returns 1 for it and
  `frame_generation` returns `None`, so the frame-generation row is hidden when
  it is selected.
* The demo lists it in the anti-aliasing row directly after TAA, and
  cycles to it with `U`. See [demo.md](demo.md).
* Like every upscaler here it is an anti-aliasing replacement: a camera should
  not also run Bevy's `TemporalAntiAliasing`. FSR 1's own TAA pass is the
  anti-aliasing, and the demo removes Bevy's TAA while an upscaler runs.
* A settings menu reads `FrameGenSupport::fsr1` to offer it, and
  `UpscalerStatus::fsr1` for the reason when it is unavailable; that field is
  `None` when it runs.
* It needs a perspective `Camera3d`. The extract step drops `Upscaling` on
  anything else (`CameraFrame::new` returns `None` for a non-perspective
  projection), so an orthographic camera keeps rendering at native resolution.
* It needs the whole target: a camera that covers only part of it (a viewport),
  or an output smaller than 32 pixels on either axis, falls back to full
  resolution.

## The three passes

All three are compute entry points in one shader module, recorded into a single
compute pass in this order, each in 8x8 workgroups covering its own resolution:

| Pass | Dispatch | Reads | Writes | Work |
| --- | --- | --- | --- | --- |
| `taa` | render size | colour, depth, motion vectors, previous history | next history | 3x3 colour statistics, variance clamp, motion-vector history fetch, blend |
| `easu` | output size | next history | `upscaled` | 12-tap edge-directed upscale |
| `rcas` | output size | `upscaled` | the view's output texture | 5-tap contrast-adaptive sharpen |

The split is deliberate. EASU and RCAS are FSR 1's own passes and follow
`ffx_fsr1.h`. The TAA is this crate's: FSR 1 is spatial and wants an
anti-aliased input, while the frame the renderer hands it is aliased and
sub-pixel jittered.

## How it is wired in

`Fsr1Upscaler` owns three pipelines, two bind group layouts, one sampler, two
history textures, one intermediate and a frame counter. `record` takes
`Fsr1UpscaleInputs`:

| Field | Type | Meaning |
| --- | --- | --- |
| `color` | `&wgpu::Texture` | the frame, scene-linear, at the render resolution; `Rgba16Float` |
| `depth` | `&wgpu::Texture` | reversed-Z depth at the render resolution; `R32Float` |
| `motion_vectors` | `&wgpu::Texture` | Bevy's motion vectors at the render resolution; `Rg16Float` |
| `output` | `&wgpu::Texture` | the upscaled frame, `Rgba16Float` with `STORAGE_BINDING`, at the output size |
| `sharpness` | `f32` | 0 to 1 |
| `reset` | `bool` | forget the frames before this one |

EASU and RCAS differ only in entry point, so they share the second layout:

| Binding | Resource | Pass |
| --- | --- | --- |
| 0 | `Params` uniform, 32 bytes | all |
| 1 | `color` | `taa` |
| 2 | `depth` | `taa` |
| 3 | `motion` | `taa` |
| 4 | history, last frame | `taa` |
| 5 | linear, clamp-to-edge sampler | `taa` |
| 6 | history, this frame (storage) | `taa` |
| 10 | source | `easu`, `rcas` |
| 11 | destination (storage) | `easu`, `rcas` |

The history and the EASU intermediate are `Rgba16Float` textures created with
`storage_texture`: `STORAGE_BINDING`, `TEXTURE_BINDING`, `COPY_SRC` and
`COPY_DST`, one mip, one sample. The history is the only filterable one, because
the TAA fetches it with a Catmull-Rom reconstruction built from bilinear taps.
Colour, depth and motion vectors are declared non-filterable and read with
`textureLoad`. At Quality at 1600x900 that is 4.9 MiB per history texture and
11 MiB for the intermediate. The output is the view target's, not the
upscaler's.

`Params` is written per recorded frame:

| Words | Field | Value |
| --- | --- | --- |
| 0, 1 | `render_size` | render width and height as `f32` |
| 2, 3 | `output_size` | output width and height as `f32` |
| 4 | `blend` | `1.0` on a reset, otherwise `0.1` |
| 5 | `sharpness` | `2^(-2 * (1 - s))`, with `s` clamped to 0..1 |
| 6, 7 | `jitter` | how far the camera jitter moved the picture, in render pixels (the FSR, DLSS and XeSS convention: Bevy's offset, negated) |

The buffer is created and filled inside `record`, mapped at creation, so each
view allocates one small uniform buffer per frame. Pipelines and textures are
created once, when the upscaler is built.

Building is synchronous (`Building::Done`): three pipelines compiled and three
textures plus a sampler allocated, all on the render thread. `Fsr1Upscaler::new`
pushes validation, out-of-memory and internal error scopes, polls them without an
async runtime, and returns `FrameGenError::Build("FSR 1: ...")` if any fired.
`prepare_upscalers` then leaves the camera at full resolution and records the
reason for `last_upscaler_error`. Nothing stands in for it. `ResizeGate` holds
a rebuild back until the request has been stable for 12 frames; the first
build is immediate.

Recording returns nothing, so a validation error raised while recording goes to
wgpu's default handler instead of `last_upscaler_error`; the error scopes cover
construction only.

The RCAS dispatch writes to `ViewTarget::post_process_write().destination_texture`,
so it flips the view target's ping-pong and everything after it reads the
upscaled picture. `upscale` runs first in `Core3dSystems::EarlyPostProcess`. It
returns early if the inputs are not filled or their size does not match the
upscaler, and the frame then stays as it was rendered. A diagnostic span,
`fsr1_upscale`, brackets the compute pass in submission order, so the profiler
shows one figure for all three dispatches.

## The anti-aliasing pass

`taa` is a small, self-contained temporal filter; it has no depth history and no
separate disocclusion mask.

1. The frame is squeezed into 0..1 with `c / (1 + max(c))`, as AMD recommends
   for HDR input, and converted to YCoCg (`Y = 0.25 r + 0.5 g + 0.25 b`,
   `Co = 0.5 r - 0.5 b`, `Cg = -0.25 r + 0.5 g - 0.25 b`). The squeeze is undone
   only at the end of RCAS. The 3x3 neighbourhood around the pixel accumulates
   first and second moments in that space.
   The same nine samples give the current frame at the pixel centre without
   the jitter. The sample drawn at pixel `q` shows the scene at
   `q + 0.5 - jitter`, so each is weighted by `exp(-2.29 d²)` of its distance
   `d = (q - p) - jitter` from the centre (a Gaussian fit of Blackman-Harris).
   Until 2026-12-07 the jittered centre sample was used as it was. The picture
   followed the jitter, which changes direction every frame, and thin and
   distant detail shook at half the frame rate. Whole-picture movement between
   frames at 4K was up to 0.04 px; it is 0.009 after, against 0.005 for Bevy's
   TAA.
2. The mean and per-channel standard deviation give a clipping box,
   `mean +/- 1.25 sigma`, widened to include the current pixel. This is the
   variance clamp: history outside the box is pulled back to it.
3. The motion vector is taken from the nearest surface in the 3x3 block
   (reversed-Z, so the largest depth), not from the centre. At a silhouette this
   keeps the foreground's motion and stops the background trailing through it.
   The cost is that a thin foreground object can lend its vector to its
   neighbours.
4. The previous position is `uv - motion`. If it falls outside the frame, the
   blend becomes 1 for that pixel: there is nothing to fetch.
5. The history is fetched with nine bilinear taps arranged as a Catmull-Rom
   kernel. That is sharper than one bilinear tap and keeps the history from
   blurring a little more every frame. The result is clamped to zero, converted
   to YCoCg and clamped to the box.
6. The output is `mix(past, current, blend)`, with `blend` 0.1 normally and 1.0
   after a reset. A 10% blend leaves 90% of a step change after one frame and
   halves it about every seven.

The pass writes the anti-aliased frame, in squeezed RGB, into the other history
texture. EASU reads that texture, not the previous one, so the current frame is
upscaled without a copy.

The camera's jitter comes from `jitter(frame, 8)`: a Halton (2, 3) offset that
repeats every eight frames, hence `jitter_phase_count` returning 8. Bevy
applies the offset to the projection, and it is passed to this shader, which
takes it out of the current frame (step 1). The history fetch uses the motion
vectors, which Bevy writes without the jitter.

## EASU

EASU is the edge-adaptive spatial upsampler, and the reason a spatial technique
can look close to native at 1.5x. It runs once per output pixel:

1. The output pixel centre is mapped into input texel space, giving a base texel
   `f` and a fractional offset. Twelve texels are loaded in the pattern
   `b c / e f g h / i j k l / n o`, which covers the 4x4 neighbourhood the
   kernel can reach.
2. Luma is `0.5 * blue + 0.5 * red + green`: twice the normalised
   `(0.25, 0.5, 0.25)` weights, which only scales the result. Edge direction and
   length are accumulated over the four central texels `f`, `g`, `j`, `k`,
   weighted by their bilinear weights. For each axis the local slope is the
   difference across the centre divided by the larger of the two adjacent
   differences, clamped to 0..1 and squared. A flat area therefore contributes
   no direction and a hard edge contributes a full one.
3. The direction is normalised, with a guard on the squared length at
   `1/32768` that selects `(1, 0)` for a zero vector. The accumulated length is
   halved and squared into 0..1.
4. Two shapes follow from that length. The kernel is stretched along the edge,
   from 1 on an axis to `sqrt(2)` on the diagonal, and narrowed across it to
   0.5 at full edge (`len2`). The window widens as the edge strengthens: `lob`
   goes from 0.5 to 0.21, and `clp = 1 / lob` from 2 to about 4.8.
5. Twelve taps, rotated into the edge's frame and scaled anisotropically, are
   weighted by a windowed kernel:
   `((25/16)((2/5) d^2 - 1)^2 - 9/16) * (lob d^2 - 1)^2`, with `d^2` clamped to
   `clp`. The weights and the colours are accumulated and divided.
6. The result is clamped to the minimum and maximum of the four nearest texels
   (`f`, `g`, `j`, `k`). That de-ringing step is what keeps the sharpened edge
   from overshooting; the edge test in the unit suite checks it.

The arithmetic is plain `f32` with exact reciprocals. AMD's reference uses
bit-level reciprocal approximations for speed; the weights, the window and the
tap pattern are the same.

## RCAS

RCAS sharpens the upscaled picture, with a negative lobe limited so it cannot
create a value outside the neighbourhood:

1. Five texels are loaded: the centre `e` and the cross `b`, `d`, `f`, `h`.
2. The ring's per-channel minimum and maximum bound the lobe. `hit_min` is how
   far the centre can go down before it reaches zero, `hit_max` how far it can go
   up before it reaches one. `lobe_rgb` is the tighter of the two.
3. `max3(lobe_rgb)` takes the least negative lobe of the three channels, so one
   scalar lobe drives all three channels instead of per-channel sharpening that
   could fringe colours. `min(..., 0)` keeps the lobe non-positive. It is
   limited to `RCAS_LIMIT = 0.25 - 1/16 = 0.1875`, "the limit of unnatural
   results", and scaled by the sharpness setting.
4. A noise term compares the centre's luma with the mean of the ring, relative to
   the ring's luma range. Where the centre stands out from a flat ring the lobe
   is halved at most; the term never removes sharpening completely.
5. The output is `(lobe (b + d + f + h) + e) / (4 lobe + 1)`, clamped to
   0..0.999 and unsqueezed.

The sharpness setting maps to the lobe through `2^(-2 (1 - s))`: 0 gives a
quarter-strength lobe, 0.5 gives half, 1 gives the full lobe. Zero is therefore
not "sharpening off"; the scale is stops below full strength, as in AMD's RCAS,
so a little sharpening always remains.

Because RCAS clamps to 0.999 in squeezed space before unsqueezing, the output
ceiling is about 999 in scene-linear units. Sun discs and extreme emissives above
that are clipped; ordinary HDR highlights are not (a value of 8 squeezes to
0.889 and comes back as 8).

## Settings

| Field | Meaning for FSR 1 |
| --- | --- |
| `technique` | `Technique::Fsr1`. `Auto` reaches it only when no other technique is available. |
| `quality` | Render resolution per axis; see the table below. |
| `sharpness` | RCAS strength, 0..1, clamped. 0 is a quarter lobe, 1 the full 0.1875 lobe. |
| `reset` | Forget the frames before this one; set it on a camera cut. The extract step clears it after one frame. |

The quality ratios are shared with the other upscalers, and FSR 1 uses them
directly (DLSS may choose its own, close by):

| Quality | Ratio | Render size at 1600x900 |
| --- | ---: | --- |
| `NativeAa` | 1.0 | 1600x900 |
| `Quality` | 1.5 | 1066x600 |
| `Balanced` | 1.7 | 941x529 |
| `Performance` | 2.0 | 800x450 |
| `UltraPerformance` | 3.0 | 533x300 |

`NativeAa` still runs all three passes: TAA at full resolution, EASU at 1:1 and
RCAS. It is FSR 1's anti-aliasing mode rather than a bypass.

At any quality the integration sets `MipBias` to
`log2(render / output) - 1.0`, so material sampling follows the lower render
resolution.

## History and cuts

The two history textures ping-pong by frame parity. `reset` from the component
is combined with `fresh` in `ViewUpscaler`. `fresh` is true for the first frame
of a newly built upscaler and for the first frame after it did not run (a paused
or inactive camera). Either forces `blend` to 1.0 for that frame. The same frame also
writes the current picture into the history, so the next frame has something to
blend with. There is no separate clear pass: a reset frame weights the current
picture at 1.0, so whatever the history holds does not contribute.

Per pixel, a history position outside the frame forces the blend to 1.0 as well,
which covers newly revealed areas at the edges. Inside the frame there is no
depth test against the previous frame. The colour clamp and the conservative
10% blend handle disocclusion; history is not rejected. That is why a
fast exposure change or a teleport resolves over tens of frames instead of one.

## Performance

A large dense test scene (since removed), AO off, one static camera, one
process per cell, 10 s warm-up and 15 s
measured, `2026-12-05`. Vulkan and DX12 at 1600x900, FPS:

| Backend | GPU | Native | FSR 1 Quality | FSR 1 Performance |
| --- | --- | ---: | ---: | ---: |
| Vulkan | Intel Iris Xe | 26.8 | 31.5 | 34.2 |
| Vulkan | AMD RX 6850M XT | 77.1 | 85.6 | 92.5 |
| DX12 | Intel Iris Xe | 18.2 | 19.3 | 19.6 |
| DX12 | AMD RX 6850M XT | 80.0 | 77.7 | 77.3 |

DX12 p99, in milliseconds, in the same order: 90 / 55 / 55 on the Iris Xe and
18 / 21 / 26 on the RX 6850M XT.

Apple A18 Pro, Metal, 2816x1762:

| Cell | FPS | p99 ms |
| --- | ---: | ---: |
| Native | 19.9 | 96.8 |
| FSR 1 Quality | **21.1** | 55.7 |
| FSR 1 Performance | 24.5 | n/a |
| FSR 1 Quality, camera tour | 22.5 | n/a |

- On Vulkan it is the fastest upscaler measured on both GPUs: +18% over native
  on the Iris Xe (31.5 against 26.8) and +11% on the RX 6850M XT (85.6 against
  77.1). Performance adds more (+28% and +20%) and is visibly softer.
- On the A18 Pro it is the only upscaler whose Quality setting beats native:
  +6%, with p99 falling from 97 ms to 56 ms. Performance adds 23% at 24.5 FPS.
  Later runs at the same settings measured 22.0 and 22.2 FPS at Quality against
  21.1 native, so the margin moves with the run.
- On the Iris Xe it is level with XeSS at Quality (31.5 against 31.1), but XeSS
  looks better, so XeSS stays the Intel recommendation.
- Over the camera tour on the Iris Xe it is +16% (34.8 against 30.0), and the
  frames match native's framing. The mean difference is 1-8/255, and the shots
  that differ are the ones that differ for every upscaler, because the capture
  lands a frame earlier or later.
- DX12 gains little. On the RX 6850M XT it is 3% below native, and a lower
  render resolution does not help (Performance matches Quality). That points at
  something other than shading, such as presentation through the Intel GPU.
  Vulkan is the recommendation there. On the Iris Xe the gain is small (19.3
  against 18.2) but p99 drops from 90 ms to 55 ms as Intel DX12's periodic
  hitches shrink.

## Image quality

At Quality the crops look like native TAA: no ringing, no halos, no ghosting.
The de-ring clamp in EASU and the bounded lobe in RCAS are what keep it that
way; the edge test in the unit suite measures the result. Performance is visibly
softer. Thin string-light wires are missed, as they are by native; XeSS and
FSR 3.1 reconstruct them from a longer history.

What EASU cannot do is invent samples that were never taken. A temporal
technique accumulates sub-pixel detail across frames. FSR 1 reconstructs from
one frame's gradients, so at the same render resolution it resolves less fine
detail than FSR 3.1 or DLSS. At 2x or 3x it relies on the kernel, not on new
information.

## Limits

* Spatial: no frame generation, no motion-vector-driven accumulation beyond the
  eight-phase TAA, and no depth history for disocclusion.
* Still and at 4K (a street view of a large dense test scene since removed,
  AO off, RTX 4090, 2026-12-07), FSR 1 at Quality
  flickers about 3.5 times as much as native TAA. The mean temporal deviation
  is 0.87 against 0.24 on 0-255 luminance; it was 1.18 before the jitter was
  taken out. It sees 44% of the pixels, and RCAS sharpens what flicker is left.
* The blend is fixed at 0.1 except on a reset; it is not exposed as a setting.
* DX12 gains little, and the RX 6850M XT was 3% below native at the time of
  measurement.
* HDR is squeezed for the whole chain, so temporal blending and all kernel
  weights are evaluated in compressed space, not in linear light. The clamp
  before `unsqueeze` caps the output at about 999.
* Perspective `Camera3d` only, full-target viewports only, `Msaa::Off` and `Hdr`
  required, and at least 32 pixels on each output axis.
* Validation is Windows Vulkan and DX12 (Iris Xe, RX 6850M XT) and macOS Metal
  (A18 Pro). Linux Vulkan is expected and WebGPU is unvalidated; WebGL2 has no
  compute shaders.

## Tests

The module has three GPU unit tests, skipped when no adapter is available
(`bevy_upscalers_REQUIRE_GPU=1` makes a missing adapter a failure). They build a
16x16 frame, upscale it to 24x24 four times with sharpness 0 and a reset on the
first frame, and read the result back:

* `flat_colour_stays_flat`: a constant colour comes back within 0.01 per
  channel, so the TAA, EASU and RCAS do not shift a flat field.
* `hdr_survives`: `(8.0, 2.0, 0.5)` comes back within 3%, which exercises the
  squeeze/unsqueeze pair and the RCAS clamp.
* `an_edge_stays_in_range_and_in_order`: a hard vertical edge stays inside the
  input's range (no ringing), rises monotonically across the edge, and reaches
  both ends. This is the de-ringing check.

They ask for `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`, which the crate requires
of its device, and pass on Windows and Mac according to
[support_matrix.md](support_matrix.md).

## Licence

MIT. EASU and RCAS follow `ffx_fsr1.h` from FidelityFX FSR 1.0, Copyright (c)
2021 Advanced Micro Devices, Inc., also MIT. No AMD runtime is linked or
shipped. See [../LICENSE](../LICENSE).
