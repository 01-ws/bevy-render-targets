# MetalFX

MetalFX is Apple's temporal upscaling family, and it is part of macOS: there is
no SDK to fetch, no DLL to stage and no licence gate. `bevy_upscalers` binds two
of its classes through `objc2-metal-fx` 0.3 and drives them from
`crates/bevy_upscalers/src/metalfx.rs`:

| Class | What it does | Needs |
| --- | --- | --- |
| `MTLFXTemporalScaler` | Upscales a jittered, motion-vectored frame from a lower render resolution. The default upscaler on Apple GPUs here. | Metal, macOS 13 or later |
| `MTLFXTemporalDenoisedScaler` | The same, and denoises raytraced lighting on the way in. Takes the guides DLSS Ray Reconstruction takes. | Metal, macOS 26 or later, Apple silicon |

Status: validated on an Apple A18 Pro (MacBook Neo, 6 CPU cores, 5-core GPU,
8 GB) running macOS 27.0.1, at 2816x1762. On that GPU Performance is 11% faster
than native and Quality breaks even. Of the techniques wired here, `Auto`
picks MetalFX on Apple ahead of FSR 3.1. The WGSL FSR passes cost more
than the lower render resolution saves on a base Apple GPU.

The rows that summarise it live in [`support_matrix.md`](support_matrix.md);
this note is the detail behind them.

## Where it sits in the frame

Both classes are Objective-C objects that encode themselves into an
`MTLCommandBuffer`. They are not compute pipelines, so wgpu cannot dispatch
them. Each frame is recorded into a wgpu command encoder of its own, opened
through `as_hal_mut`, labelled `metalfx`, finished, and added to the frame with
`ctx.add_command_buffer`. That is the point in the frame where FSR 1 records
its passes, but into a command buffer of its own rather than the frame's
encoder. Metal tracks hazards on wgpu's textures itself, so nothing is
barriered around the encode.

Two consequences are written into the code:

- wgpu's Metal command buffers do not retain the textures they read. The four
  textures of the scaler, or the eight of the denoiser, are cloned and dropped
  in `on_submitted_work_done`, so they outlive the submission without a second
  copy of the picture.
- The output is the view's main post-process texture from
  `ViewTarget::post_process_write()`, the same texture every other upscaler
  writes, so what follows (tonemapping, UI) needs no special case.

The scaler is built on the render thread, not on the background build thread
FSR's is, because MetalFX compiles its pipelines when the scaler is created. A
stall there belongs to a resolution or quality change, where one is expected.
`ResizeGate` still waits for the window size to hold still for twelve frames
before a rebuild, so dragging a window edge does not compile a scaler per
frame.

Both descriptors set `requiresSynchronousInitialization`. Without it the
pipelines compile in the background and the first frames come out empty from
the temporal scaler, or from a slower stand-in from the denoised one.

## Inputs and conventions

| Input | Format | What it holds |
| --- | --- | --- |
| Colour | `Rgba16Float` | The frame, scene-linear HDR, before tonemapping, at the render resolution |
| Depth | `R32Float` | Bevy's reversed-Z depth at the render resolution; `setDepthReversed(true)` |
| Motion vectors | `Rg16Float` | Bevy's prepass vectors, in texture coordinates |
| Output | `Rgba16Float` | The upscaled frame, at the output resolution |

- **Motion vectors** are scaled by `-render_size`, the same conversion FSR 3.1,
  FSR 4, XeSS and DLSS get. Bevy writes how far a pixel came from, in texture
  coordinates, and the techniques want the way back to the previous frame, in
  pixels.
- **Jitter** is negated. Bevy jitters the projection, which moves the picture
  the other way. This is the convention FSR and XeSS share, and it was settled
  by looking: with the sign flipped, thin lines come out doubled.
- **Jitter phases** are `ceil(8 × ratio²)`, the count the other temporal
  techniques use at the same ratio: 18 at Quality, 24 at Balanced, 32 at
  Performance, 72 at Ultra. The sequence is Halton (2, 3), centred, so no
  offset is more than half a pixel from the sample it belongs to.
- **Depth** must be the prepass Bevy already writes. `Upscaling` requires
  `DepthPrepass`, `MotionVectorPrepass`, `TemporalJitter`, `MipBias(0.0)` and
  `Hdr`. The camera must be a perspective `Camera3d` with `Msaa::Off` that
  covers its whole target. Leave TAA off: two temporal filters in a row is one
  too many.

## Settings

`Upscaling` on the camera is the whole interface:

| Field | Effect here |
| --- | --- |
| `technique` | `Technique::MetalFx`, or `Auto`, which reaches it on Apple after DLSS, FSR 4 and XeSS, and before FSR 3.1 and FSR 1 |
| `quality` | `NativeAa`, `Quality`, `Balanced`, `Performance`, `UltraPerformance`, which render at 1/1.0, 1/1.5, 1/1.7, 1/2 and 1/3 of the output size per axis |
| `sharpness` | Ignored. MetalFX has no sharpening stage, as DLSS has none any more; the slider is FSR's |
| `reset` | Forgets the frames before this one; see below |
| `RayReconstruction` on the entity | Swaps the denoised scaler in for the temporal one |

The quality presets are the same five every technique gets, but the scale they
ask for has to be one the GPU supports. `MTLFXTemporalScalerDescriptor` reports
`supportedInputContentMinScaleForDevice` and `supportedInputContentMaxScaleForDevice`, and a preset outside
that range is refused when the scaler is built, with both bounds in the
message. Nothing is substituted.

There is no frame generation. `FrameGenSupport::max_multiplier` returns 1 for
MetalFX, so a `FrameGeneration` component on the same camera does nothing.
MetalFX frame interpolation exists in the framework but is not wired here.

## Exposure

`setAutoExposureEnabled(true)` is set for both scalers, because the input is
scene-linear HDR before tonemapping and MetalFX finds the exposure itself. With
it off, MetalFX clips at 2047: everything brighter comes out flat, and the
picture loses its highlights. This is why `Upscaling` requires `Hdr` on the
camera rather than merely recommending it.

## What is checked at creation

Four things are checked, each with its own message, so a failure names its
cause:

1. **The device.** `MTLFXTemporalScalerDescriptor::supportsDevice` (or the
   denoised class's) answers for the raw `MTLDevice` behind the wgpu device.
   Off Metal the answer is "Metal only"; a Metal device without the class gets
   "<GPU name> does not support the MetalFX temporal scaler".
2. **The scale.** As above, for instance "a scale of 1.70 is outside what this
   GPU supports (1.00 to 2.00)", with a thousandth of slack for rounding.
3. **The texture usages.** The class reports what its inputs and its output
   need. What it asks for on the inputs has to fit inside
   `ShaderRead | ShaderWrite` (they are created as storage textures), and on
   the output inside that plus `RenderTarget` (it is the view's main texture).
   A mismatch fails with both sets listed.
4. **The formats.** The descriptor fixes them: `RGBA16Float` colour and output,
   `R32Float` depth, `RG16Float` motion. The view's inputs are made in exactly
   those formats, so there is no negotiation.

A failure is a `FrameGenError::Native` with a `MetalFX:` prefix. It is logged,
recorded in `UpscalerStatus::metalfx` and `last_upscaler_error()`, and the
camera renders at full resolution: no technique stands in for one that is not
there.

## History and camera cuts

MetalFX accumulates over frames, so it has to be told when the previous frame
is not a valid predecessor. `Upscaling::reset` is set on a cut, consumed when
the frame is extracted, and reaches `setReset` (temporal) or
`setShouldResetHistory` (denoised). Two more cases reset it without the
application asking. One is the first frame after a scaler is built
(`ViewUpscaler` marks it fresh, which covers a resolution or quality change).
The other is the first frame after any frame in which the upscaler did not
run, which covers a failure and a wait for guides.

The denoised scaler is stricter about ordering. Its `encodeToCommandBuffer:`
waits until the command buffer of its previous frame has been submitted. Bevy
submits one frame at a time, so the demo never waits. A test that recorded
several frames before submitting any hung there, which is why the test submits
each frame as it goes.

## The denoised scaler

`MetalFxDenoiser` is the `MTLFXTemporalDenoisedScaler`: it denoises and upscales
in one step, like DLSS Ray Reconstruction, and it takes the upscaler's place
rather than sitting under it. A camera asks for it with the same
`RayReconstruction` marker and the same `RayReconstructionGuides` as DLSS RR.
When it is switched off, the camera's own upscaler selection comes back.

The guides, all at the render resolution:

| Guide | Format | Contents |
| --- | --- | --- |
| Diffuse albedo | `Rgba8Unorm` | Base colour of what is not metal |
| Specular albedo | `Rgba8Unorm` | What the surface reflects towards the camera |
| Normal | `Rgba16Float` | World-space normal in `xyz` |
| Roughness | `R32Float` | Perceptual roughness, on its own because MetalFX reads it from a texture of its own |

Two differences from the temporal scaler matter:

- **No content-size inputs.** The temporal scaler has
  `setInputContentWidth`/`Height` for rendering into part of a larger texture.
  The denoised one has no such pair, so colour and every guide are exactly the
  render size, and the view is built that way.
- **It takes the camera's matrices.** `setWorldToViewMatrix:` and
  `setViewToClipMatrix:` take a `simd_float4x4` by value and are not bound in
  `objc2-metal-fx` 0.3, so they are sent by hand. The struct is `#[repr(C)]`
  with four columns of `float32x4_t` (aarch64) or `__m128` (x86_64), encoded as
  clang encodes `simd_float4x4`: a nameless struct holding an array of four
  vectors. The matrices are the view's, without the jitter. The scaler is asked
  `respondsToSelector:` first, and a warning is logged once if it says no.

In `bevy_render_targets` the guide pass writes the roughness texture, and
`SolariDenoiser::MetalFxDenoiser` selects it. `denoiser.rs` carries the value,
its lock name (`metalfx-denoiser`) and the reason it cannot run ("MetalFX does
not run here: ..." off Apple, the runtime's own where macOS is older than 26).
See [`solari-denoising.md`](solari-denoising.md).

A18 Pro, 2816x1762, MetalFX Performance (1408x881), Courtyard view, Solari,
`dist` build:

| Denoiser | ReSTIR | FPS | 1% low |
| --- | --- | ---: | ---: |
| MetalFX Denoiser | off | 11.6 | 8.8 |
| SVGF, then MetalFX's temporal scaler | off | 12.4 | 11.3 |
| none, MetalFX's temporal scaler | on | 14.0 | 7.1 |

It costs about 6 ms a frame more than SVGF with the temporal scaler on this
GPU. The picture is free of grain, small text is sharper than behind SVGF, and
thin wires against the sky smear a little. As with Ray Reconstruction, primary
surface replacement for mirrors is not implemented.

## Measured on the A18 Pro

Apple A18 Pro, Metal, 2816x1762, AO off, static camera 1, 10 s warm-up, 15 s
measured, all cells in one session (2026-12-05):

| Cell | FPS | p99 ms |
| --- | ---: | ---: |
| Native | 21.1 | 54.4 |
| FSR 1 Quality | 22.0 | 56.5 |
| MetalFX Quality | 20.6 | 54.0 |
| **MetalFX Performance** | **23.5** | 53.6 |
| MetalFX Quality, camera tour (51.55 s) | 21.2 | 90.3 |

- **Performance** is 11% over native. **Quality** roughly breaks even, at 2%
  under: the scaler costs about what rendering at 1.5x lower resolution saves
  on a 5-core GPU. An earlier run the same day gave 19.8 and 22.5.
- **Detail:** MetalFX rebuilds the thin string-light wires as clean single
  lines, which native and FSR 1 lose, and Performance looks as sharp as Quality
  in the crops.
- **Motion:** over the tour, frames match FSR 1's framing with no smearing or
  ghosting.
- **Bright-light hue:** where a very bright light meets dark metal (the lantern
  frames), MetalFX's edge blending turns the orange glow slightly yellow. Flat
  bright areas keep their level and hue, which a unit test pins at
  4000/1500/600. Working around it would cost two more full-screen passes, so
  it is left as is.

Raw data: `%TEMP%\cortao-runs\mac-metalfx\` (bench.jsonl, stills, 24 tour
shots).

## Limits

- **No sharpness, no frame generation.** Neither is wired here.
- **Temporal only.** Only the temporal classes are bound, so depth and motion
  vectors are mandatory and materials without a depth and motion prepass ghost,
  as they do under Bevy's TAA.
- **Scale is the GPU's.** The presets are ours; which of them work is the
  device's. The error names the range rather than guessing.
- **macOS 26 for the denoiser.** Below that, `supportsDevice` says no and the
  status carries the runtime's reason.
- **Apple and Metal only.** On every other target the module is not compiled
  and the status reads "Apple only (MetalFX on Metal)".
- **No per-pass timings.** Apple GPUs have no timestamp queries inside passes,
  so `BISTRO_GPU_TIMINGS` adds nothing for MetalFX; the cost is read from frame
  rates, not from a span (see [`remaining-work.md`](remaining-work.md)).
- **No mirror replacement.** Primary surface replacement for mirrors is not
  implemented, as with DLSS RR.

## Using it

```rust
use bevy::prelude::*;
use bevy_upscalers::prelude::*;

commands.spawn((
    Camera3d::default(),
    Msaa::Off,
    Upscaling {
        technique: Technique::MetalFx, // or Auto
        quality: UpscalingQuality::Performance,
        ..default()
    },
));
```

Show only what the machine can run:

```rust
fn offer(support: Res<FrameGenSupport>, status: Res<UpscalerStatus>) {
    let _temporal = support.metalfx;           // the temporal scaler
    let _denoised = support.metalfx_denoiser;  // the denoised scaler, macOS 26+
    if let Some(why) = &status.metalfx {
        info!("MetalFX: {why}");
    }
}
```

Packaging needs nothing: the framework ships with the system, and
[`shipping.md`](shipping.md) says so in one paragraph rather than a section on
runtime staging.

## Tests

The GPU unit tests build a scaler on whatever Metal device the machine has,
and skip with the reason where there is none. Each writes a sentinel into the
output first. wgpu clears a texture it has not seen written before it is read,
and MetalFX writes behind wgpu's back. The sentinel therefore both marks the
texture written and shows whether MetalFX ran at all.

| Test | What it pins |
| --- | --- |
| `flat_colour_stays_flat` | 0.5/0.25/0.125 in, the same out within 2% |
| `hdr_survives` | 8.0/2.0/0.5 keeps its level within 5% |
| `very_bright_light_keeps_its_level_and_hue` | An emissive at 4000/1500/600 next to 0.1 keeps level and hue within 2% |
| `an_edge_stays_where_it_is` | A black/white edge does not move or ring |
| `the_denoiser_keeps_a_flat_wall_flat` | A 0.25 grey wall through the denoised scaler stays between 0.2 and 0.3 (0.2498 to 0.2510 on the A18 Pro), and the matrix setters are there |

## What is left

Three things are left, none of them blocking. They are the yellow edge on very
bright lights against dark metal, primary surface replacement for mirrors, and
encoder-level timestamps (or an Xcode Metal capture) to put a number on the
scaler itself instead of on the frame rate it produces.
