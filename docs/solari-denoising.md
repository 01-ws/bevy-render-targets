# Solari: denoisers and ReSTIR

State on 2026-12-06. Bevy 0.20.1, wgpu 30. Windows 11 with Vulkan, macOS 27
with Metal.

Solari traces a few rays per pixel and has no denoiser of its own. Until
something averages its output, the picture is grain. This document says what
now averages it, on which GPU, what it costs, and how ReSTIR fits in.

## What exists now

`RenderFeatures::solari_denoiser` selects the denoiser per camera. A value
that cannot run is kept as selected, the camera renders as with `None`, and
`SolariDenoiserReasons` says why. Nothing else is substituted.

| Value | What it is | Runs on | Also upscales |
|---|---|---|---|
| `None` (default), shown as `Off` | nothing | everything | no |
| `DlssRayReconstruction`, shown as `DLSS RR` | NVIDIA DLSS Ray Reconstruction through the NGX binding | RTX GPUs, Vulkan, built with `dlss` | yes, replaces the upscaler |
| `Svgf`, shown as `SVGF` | the workspace's filter in WGSL (`shaders/solari_svgf.wgsl`) | every GPU and API that runs Solari: seen on AMD and NVIDIA with Vulkan and on Apple with Metal | no, the camera's upscaler or TAA follows |
| `MetalFxDenoiser`, shown as `MetalFX Denoiser` | Apple's `MTLFXTemporalDenoisedScaler` through the MetalFX binding | Apple GPUs, Metal, macOS 26 or later, built with `metalfx` | yes, replaces the upscaler |

In the demo: `BISTRO_SOLARI_DENOISER=dlss-rr`, `svgf` or `metalfx-denoiser`
(default `none`).
The benchmark line reports `solari_denoiser`, `solari_denoiser_running`,
`solari_denoiser_unavailable` and `solari_restir`.

Reasons a machine reports (examples from the two GPUs here):

- RX 6850M XT, `dlss-rr`: "DLSS does not run here: AMD RadeonT RX 6850M XT is
  not an NVIDIA GPU". Solari keeps running, without a denoiser.
- A build without `dlss`: "built without the `dlss` feature".
- A device without what Solari needs (DX12 in wgpu 30): "Solari does not run
  here: ...", for both denoisers.

Availability is asked of the device and the runtime, never read from a GPU's
name: `Svgf` needs what Solari needs (the device's features), and DLSS RR
needs NGX to report the feature.

## DLSS Ray Reconstruction

### Route

Two routes were on the table:

- (a) Extend the NGX binding (`crates/bevy_upscalers/src/dlss/`) with a
  Ray Reconstruction mode and feed it guide buffers made here.
- (b) Switch on Bevy's `bevy/dlss` (`dlss_wgpu`) and use the guide resolve
  that `bevy_solari` already has.

Route (a) was taken. Reasons:

- (b) brings a second NGX binding into the process next to ours. Both would
  initialise NGX on the same device and both hook device creation to request
  Vulkan extensions. The upscaler and frame generation would have to move to
  `dlss_wgpu` too, or the two would have to be taught to share.
- (b) needs the NVIDIA SDK at build time through `dlss_wgpu`'s own mechanism
  (`DLSS_SDK` environment variable, bindgen, libclang). Ours declares the few
  NGX entry points by hand and a build without `dlss` contains no NVIDIA code
  at all. That stays true: `denoiser.rs` compiles without `dlss`, without
  `upscaling` and without `solari`, and reports the missing feature as the
  reason.
- Ray Reconstruction is the same NGX call sequence as Super Resolution with
  feature id 13 and five more inputs. In this binding that was about 150 lines.

What (a) costs: `bevy_solari` compiles its guide-buffer shader
(`resolve_dlss_rr_textures.wesl`) only under Bevy's `dlss` feature, so the
workspace cannot call it. `shaders/solari_guides.wgsl` is the port of the part that
needs no ray tracing. Left out is primary surface replacement: Solari's
version follows a mirror's reflection and describes the reflected surface to
the denoiser. Ours describes the mirror, and the reflection moves with the
mirror's motion vectors. Rough and diffuse surfaces, which is nearly all of
the Bistro, are unaffected.

### How it is wired

- `bevy_upscalers`: `DlssUpscaler::new(.., ray_reconstruction: bool)` creates
  NGX feature 13 (`DLSS.Denoise.Mode` = DL unified, packed roughness, hardware
  depth) and evaluates it with `DLSS.Input.DiffuseAlbedo`,
  `DLSS.Input.SpecularAlbedo`, `GBuffer.Normals` (roughness in alpha) and
  `GBuffer.SpecularMvec`. A camera asks for it with the `RayReconstruction`
  marker; the guides arrive as a `RayReconstructionGuides` component on the
  render-world view. `FrameGenSupport::dlss_ray_reconstruction` and
  `UpscalerStatus::dlss_ray_reconstruction` report availability.
- `bevy_render_targets`: `solari_denoise.rs` fills the guides from Bevy's
  deferred G-buffer after the prepass. `denoiser.rs` holds the setting, the
  reasons and the rule that Ray Reconstruction takes the place of the
  upscaler: `upscaler_quality` is its quality, and `upscaler == Off` means
  full resolution (DLAA).
- The NGX stub used by the tests knows feature 13
  (`ray_reconstruction_reads_the_guides`).

### The runtime library

Ray Reconstruction needs `nvngx_dlssd.dll`. The SDK copy the build fetches
(`target/dlss-sdk/v310.9.16`) holds `nvngx_dlss.dll` and `nvngx_dlssg.dll`
only; `build.rs` never asked for the third one.

On the validation machines it runs anyway: NGX loads the copy NVIDIA's driver service
downloaded (`C:\ProgramData\NVIDIA\NGX\models\dlssd\versions\20318480\`,
which is 310.9.16).

Nothing depends on the file to build or to run. NGX is asked whether the
feature is available. If it says yes, Ray Reconstruction runs, whoever brought
the library. If it says no and the file is neither next to the executable nor
in a directory NGX was told of, the reason in `SolariDenoiserReasons` is
"runtime not found: nvngx_dlssd.dll" (`libnvidia-ngx-dlssd.so` on Linux). If
it says no with the file present, NGX's own reason is passed on. The "no"
cases are covered by unit tests (`a_missing_ray_reconstruction_library_is_named`,
`a_library_is_found_by_the_start_of_its_name`); they could not be produced on
the validation laptop without removing NVIDIA's copy.

To ship it: `scripts/fetch_vendor_sdks.ps1` downloads it into `vendor/`
with the other two DLSS libraries
(`lib/Windows_x86_64/rel/nvngx_dlssd.dll` of the tag `v310.9.16`,
48,343,664 bytes, checked against the id git gives the file in NVIDIA's
repository), and `cargo xtask dist` packages it from there. The build script
does not fetch it. Linux (`libnvidia-ngx-dlssd.so.310.9.16`, same tag) is
not covered by the script.

### Result on the RTX 3050 Ti

Day and night screenshots were looked at (`target/tmp/denoise/nv_rr_*.png`).
Both are clean: no grain, sharp shadows, legible signs, stable string lights.
Without a denoiser the same views are grain, and with ReSTIR off they are
also far too dark (most likely TAA rejecting the few very bright samples;
not investigated).

The cost is the problem on this 4 GB card. At full resolution Ray
Reconstruction takes about 27 ms per frame (see the table below). It is an
upscaler, and that is how it has to be used here: at Performance quality the
frame rate is above the un-denoised full-resolution one.

## ReSTIR

### What Solari's ReSTIR does

Every frame, for every pixel, Solari builds one light path: a few candidate
lights for direct light (`primary_di_samples`), then a bounce that ends in
the world cache for indirect light. Used directly (`no_restir.wesl`, one
pass), that path is the pixel's lighting. It is unbiased and very noisy.

With `SolariLighting::restir` on (`restir.wesl`, two passes), the path goes
into a reservoir instead, and the pixel may swap it for a better one:

1. Temporal reuse. The reservoir the same surface held last frame is found
   through the motion vectors and the previous frame's G-buffer and depth
   (which Bevy keeps for this, a second copy of both), and merged with the new
   path. `confidence_weight_cap` limits how many frames one sample can live.
2. Spatial reuse. The reservoir of one random neighbour within 30 pixels is
   merged as well.
3. Shading. The surviving sample lights the pixel.

Each merge re-evaluates the other pixel's sample at this pixel and traces
visibility rays so that a sample from the lit side of a wall is not reused in
its shadow. The effect is that a pixel's one sample per frame is as good as
if it had chosen among dozens.

### What it costs

- Two full-screen compute passes instead of one, and several more visibility
  rays per pixel.
- Two reservoir buffers and the previous frame's G-buffer and depth.
- Lag: reused samples follow a changing light a few frames late.

Bevy's own default is off, with the note that modern denoisers cope with
noisy input. The measurements agree for DLSS Ray Reconstruction and disagree
when there is no denoiser.

### Measurements

Dev build with `--features full`, 1600x900 window, Bistro courtyard camera,
standing still, Vulkan. Each run: 8 s warm-up, 2 s measured. Runs overlapped
by another build or demo run were repeated. Frame rates in FPS.

RTX 3050 Ti Laptop (4 GB), driver 621.40:

| Denoiser | Resolution | ReSTIR on | ReSTIR off | ReSTIR costs |
|---|---|---|---|---|
| none | full | 19.6 | 32.3 | 20 ms |
| none, night | full | 18.3 | | |
| none, DLSS SR Performance | half | 40.2 | | |
| DLSS-RR | full (DLAA) | 12.8 | 17.2 | 20 ms |
| DLSS-RR, night | full (DLAA) | 11.3 | 17.2 | 30 ms |
| DLSS-RR | Performance (half) | 35.5 | 42.2 | 4.5 ms |
| SVGF | full | not measured (*) | 26.9 | |
| SVGF, night | full | 16.8 | | |

(*) Both attempts were overlapped by another demo run on the same GPU
before the XG Mobile went back to AMD. The night row is the clean one.

What each denoiser costs on this card, from the rows above: DLSS-RR at full
resolution 27 ms (32.3 to 17.2 FPS), SVGF at full resolution 6 ms (32.3 to
26.9 FPS).

RX 6850M XT (12 GB), XG Mobile:

| Denoiser | Resolution | ReSTIR on | ReSTIR off | ReSTIR costs |
|---|---|---|---|---|
| none | full | 9.0 | 21.9 | 65 ms |
| SVGF | full | 9.1 | 21.5 | 63 ms |
| SVGF, night | full | 9.0 | 22.1 | 66 ms |
| DLSS-RR | | does not run, reason reported | | |

SVGF costs under 1 ms per frame on this GPU (21.9 to 21.5 FPS). ReSTIR costs
65 ms, three times what it costs on the RTX 3050 Ti: the extra visibility
rays are what this GPU is slow at.

### Decision

`SolariDenoiser::default_restir()` holds the default per denoiser, and the
demo now follows it unless `BISTRO_SOLARI_RESTIR` is set.

| Denoiser | ReSTIR default | Why |
|---|---|---|
| `None` | on | Off is faster and unusable: grain, and too dark after TAA. |
| `DlssRayReconstruction` | off | Day and night pictures with and without are equally clean in a still view. Off is 34% faster at full resolution and 19% at Performance. |
| `Svgf` | off | Day and night stills are clean without it. On the RX 6850M XT off is 21.5 FPS and on is 9.1; on the RTX 3050 Ti off is 26.9. |
| `MetalFxDenoiser` | off | As for Ray Reconstruction: the denoiser is made for noisy input, and the A18 Pro has no frames to spare for the extra rays. |

### In motion (fly-through, 2026-12-06)

ReSTIR's reuse helps most when the camera moves and history is thin, so the
defaults above were checked on the camera tour (51 s around the square,
through dusk into night), with pictures taken along the way
(`BISTRO_BENCH_MOTION=tour BISTRO_TOUR_SHOTS=n`).

| GPU | Denoiser | Upscaling | ReSTIR off | ReSTIR on |
|---|---|---|---|---|
| RX 6850M XT, Vulkan, 1600x900 | SVGF | FSR 3.1 Quality | 39.8 FPS, 1% low 28.0 | 19.4 FPS, 1% low 14.4 |
| RTX 3050 Ti, Vulkan, 1600x900 | DLSS RR | its own, Performance | 40.9 FPS, 1% low 26.2 | 38.1 FPS, 1% low 24.9 |
| A18 Pro, Metal, 2816x1762 | MetalFX Denoiser | its own, Performance | 12.0 FPS, 1% low 8.8 | 11.2 FPS, 1% low 8.7 |

With SVGF and with DLSS RR the moving picture without ReSTIR is as clean as
with it: no grain in either, the same softness in foliage. With SVGF and
ReSTIR on, a lit wall shows a few bright specks that the run without it
does not have. The defaults stay off.

## GPUs with no NVIDIA denoiser

### Candidates

Researched from the vendors' own pages on 2026-12-06.

| Candidate | AMD Vulkan, Windows | AMD Vulkan, Linux (BC-250) | Apple Metal | Licence | Verdict |
|---|---|---|---|---|---|
| Own WGSL filter (SVGF style) | yes | yes | yes, once Solari runs there | ours, MIT | built, see below |
| MetalFX denoised scaler | no | no | yes, macOS 26 | OS framework | built, see below |
| AMD FSR Ray Regeneration | no | no | no | binary DLL | covers none of the targets here |
| NVIDIA NRD (ReBLUR, ReLAX) | yes | yes, untested on RADV | unverified | NVIDIA RTX SDKs licence | possible as opt-in, not as local code |
| Intel OIDN | no | no | no | | not real-time |

- **FSR Ray Regeneration** (FSR SDK 2.1.0 of 2025-12-10, now 1.2.1 in SDK
  2.4.0). AMD's manual states "requires an AMD Radeon RX 9000 Series GPU or
  later", DirectX 12 with Shader Model 6.6, Windows 11. The SDK readme lists
  Vulkan as not supported for it. It denoises only, takes up to seven
  separate signals, and loads through the same signed-DLL loader as FSR 4
  (`amd_fidelityfx_denoiser_dx12.dll`). It cannot run on the RX 6850M XT, on
  the BC-250 or on Vulkan at all, and Solari does not run on DX12 in wgpu 30.
  Sources: <https://gpuopen.com/manuals/fsr_sdk/techniques/denoising/>,
  <https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/main/readme.md>.
- **MetalFX `MTLFXTemporalDenoisedScaler`** (macOS 26). Denoises and upscales
  in one step, like Ray Reconstruction, and takes the same guides: colour,
  depth, motion, diffuse albedo, specular albedo, world normal, roughness.
  It works on a plain `MTLCommandBuffer`. `objc2-metal-fx` binds it from
  0.3.2 on; the two view-matrix setters are missing there and need a manual
  message send. Bevy has an open PR for it (bevyengine/bevy#26306). A
  third-party measurement on an M2 Pro gives 17 ms at 1080p native and 8.6 ms
  for 720p to 1080p, so it is to be used as an upscaler too. Sources:
  <https://developer.apple.com/documentation/metalfx/mtlfxtemporaldenoisedscaler>,
  <https://developer.apple.com/videos/play/wwdc2025/211/>.
- **NRD** (v4.18.1). The licence is the NVIDIA RTX SDKs License of 2021 and
  has not changed. It allows shipping NRD inside an application in object
  form and forbids putting it under an open-source licence, so a WGSL port
  under MIT is out. It is not tied to NVIDIA GPUs. Using it would mean
  compiling its HLSL to SPIR-V and passing that through wgpu, as an opt-in
  feature with its own licence, on Vulkan only. 31 compute entry points; the
  quality is the best of the vendor-neutral options. Source:
  <https://github.com/NVIDIA-RTX/NRD/blob/master/LICENSE.txt>.
- **Own WGSL filter.** The only candidate that covers every target and stays
  the local code. Weakest of the four in reflections.

### Recommendation

1. The own WGSL filter is the baseline everywhere. It is built and is the
   `Svgf` value.
2. On Apple, the MetalFX denoised scaler is the step up from SVGF. It is
   built and is the `MetalFxDenoiser` value (section below).
3. NRD only if SVGF's reflections turn out not to be good enough on AMD, and
   only as a separately licensed opt-in. That is the maintainer's call.
4. FSR Ray Regeneration: nothing to do until a target has an RX 9000 GPU and
   Solari runs on DX12.

### The MetalFX denoised scaler (`MetalFxDenoiser`)

Built 2026-12-06. It takes the upscaler's place, like Ray Reconstruction:
`upscaler_quality` is its quality, and the camera's own upscaler selection
is kept for when the denoiser is switched off.

- `bevy_upscalers`, `metalfx.rs`: `MetalFxDenoiser` next to the temporal
  scaler, `denoiser_available(device)` (the class exists and
  `supportsDevice:` says yes), `FrameGenSupport::metalfx_denoiser` and
  `UpscalerStatus::metalfx_denoiser`. A camera asks for it with the same
  `RayReconstruction` marker and the same `RayReconstructionGuides` as DLSS
  RR; the guides gained a texture with the roughness alone, which MetalFX
  wants apart from the normals.
- Conventions, taken from Bevy's open PR (bevyengine/bevy#26306) and checked
  on the A18 Pro: world-space normals in RGBA16F, perceptual roughness in
  R32F, reversed depth, automatic exposure, the jitter negated, colour and
  guides exactly the render size (the denoised scaler has no content-size
  inputs).
- `objc2-metal-fx` 0.3.2 binds the class except for `setWorldToViewMatrix:`
  and `setViewToClipMatrix:`, which take a `simd_float4x4` by value. Those
  two are sent by hand with a four-vector struct of its own; the scaler is
  asked whether it responds to them first.
- The scaler's `encodeToCommandBuffer:` waits until the command buffer of
  its previous frame has been submitted. Bevy submits a frame at a time, so
  the demo never waits; a test that recorded several frames before
  submitting any hung there.
- `bevy_render_targets`: the guide pass writes the roughness texture;
  `denoiser.rs` has the value, its reason ("MetalFX does not run here:
  ..." off Apple, the runtime's own where macOS is older than 26), `upscales()` for the two
  denoisers that take the upscaler's place, and the policy lock
  `metalfx-denoiser`.
- Test on the Mac: `the_denoiser_keeps_a_flat_wall_flat` (a grey wall goes
  in at 0.25 with noise-free guides and comes out between 0.2498 and 0.2510).

A18 Pro, 2816x1762, MetalFX Performance (render size 1408x881), Courtyard
view, Solari, `dist` build:

| Denoiser | ReSTIR | FPS | 1% low |
|---|---|---|---|
| MetalFX Denoiser | off | 11.6 | 8.8 |
| SVGF, then MetalFX's temporal scaler | off | 12.4 | 11.3 |
| none, MetalFX's temporal scaler | on | 14.0 | 7.1 |

The picture is free of grain, and small text (the menu board) is sharper
than behind SVGF; thin wires against the sky (the hanging lamps) smear a
little. That is said of what is lit: Solari on this Mac lights with the sun
only (see "Per machine"), so most of this view is dark with any denoiser. It costs about 6 ms a frame more than SVGF with the temporal scaler
on this GPU. Left out, as with Ray Reconstruction: primary surface
replacement for mirrors.

### SVGF with every upscaler

SVGF runs at render resolution, between Solari and whatever the camera
upscales with. Every upscaler of `bevy_upscalers` renders into the corner of
the full-size textures (`MainPassResolutionOverride`), and the filter works
on that corner, so there is one path for all of them. `effective_upscaler`
leaves the camera's selection alone (unit test
`ray_reconstruction_takes_the_place_of_the_upscaler` goes through all seven).

| After SVGF | Where it was run | Result |
|---|---|---|
| TAA (no upscaler) | RX 6850M XT, RTX 3050 Ti | runs |
| FSR 1 | RX 6850M XT | runs |
| FSR 3.1 | RX 6850M XT, RTX 3050 Ti (build without `dlss`) | runs |
| DLSS SR | RTX 3050 Ti | runs |
| MetalFX | A18 Pro | runs |
| XeSS | nowhere yet | possible on Vulkan, not run |
| FSR 4 | nowhere | cannot be combined with Solari today |

FSR 4 is a DX12 runtime, and Solari does not run on DX12 in wgpu 30. On
Vulkan `UpscalerReasons` says why FSR 4 is missing; on DX12 `LightingReasons`
and `SolariDenoiserReasons` say why Solari is. Nothing is substituted in either
case. XeSS has had a Vulkan path since 2026-12-05 ([`xess.md`](xess.md)), so
XeSS after SVGF on Vulkan is a combination nothing forbids and nobody has run.
No code of the filter stands in the way of either.

FSR 1 is the weakest partner: it is spatial, so nothing after the filter
averages over time, and a little grain stays in foliage.

Two changes came out of running behind upscalers and on the Mac, where the
first version left black speckles on sunlit ground:

- Without ReSTIR Solari looked at 8 lights per pixel. With the Bistro's
  hundreds of lamps those rarely include the sun, so sunlit ground got one
  very bright sample every twenty-odd frames. `solari.rs` now asks for 32
  when ReSTIR is off (`primary_di_samples`). It costs no rays: 21.5 to 21.2
  FPS on the RX 6850M XT.
- The filter judged a neighbour's luminance against the pixel's own variance.
  A pixel whose samples had all been black was sure of being black. It now
  uses the variance of the 3x3 pixels around it, as the SVGF paper does.

One benchmark per GPU, Solari with SVGF, ReSTIR off, the camera tour with its
day and night cycle (51 s, dev build on Windows, release build on the Mac):

| GPU | API | Output | Upscaler | FPS | p95 frame | Screenshot |
|---|---|---|---|---|---|---|
| RX 6850M XT | Vulkan | 1600x900 | FSR 3.1 Quality | 38.2 | 33.3 ms | `target/tmp/denoise/amd_svgf2_fsr31_tour-tour-01.png` |
| RTX 3050 Ti, build without `dlss` | Vulkan | 1600x900 | FSR 3.1 Quality | 38.4 | 29.5 ms | `target/tmp/denoise/nv_svgf2_fsr31_tour.png` |
| A18 Pro | Metal | 2816x1484 | MetalFX Performance | 6.9 | 167 ms | `target/tmp/denoise/mac_svgf2_tour.png` |

Still views on the same settings: RX 6850M XT with FSR 3.1 Quality 32.8 FPS
and with FSR 1 Performance 50.3 (before the two changes); RTX 3050 Ti with
DLSS SR Performance 44.1, against 42.2 for DLSS RR at Performance; A18 Pro
with MetalFX Performance 6.9, against 8.2 without a denoiser. The tour shot
on the RX 6850M XT was 4 FPS lower with its four screenshots, which cost
frames.

The A18 Pro is slow at Solari itself, not at the filter: without a denoiser
and with ReSTIR on at full resolution it makes 1.1 FPS.

### The WGSL filter (`Svgf`)

`crates/bevy_render_targets/src/solari_svgf.rs` and
`shaders/solari_svgf.wgsl`. Five compute passes after the opaque pass and
before glass is drawn:

1. Temporal. The surface colour (diffuse plus specular albedo from the
   G-buffer) is divided out of Solari's picture and emissive light is taken
   off, which leaves the light. That is blended with what the same surface
   gathered over up to 32 earlier frames, found through the motion vectors
   and accepted only where last frame's normal and distance match. The
   variance of the light's luminance over those frames is kept alongside.
2. Four a-trous passes, 5x5 taps at 1, 2, 4 and 8 pixels apart. A neighbour
   counts by how well its normal, its distance (against the surface's own
   slope) and its luminance (against the pixel's variance) match.
3. The last pass multiplies the surface colour back in, adds the emissive
   light and writes the view target. Sky pixels are not touched.

Memory: six RGBA16F textures at render resolution, 69 MB at 1600x900. It
runs at render resolution, so it gets cheaper with an upscaler behind it.

Known limits:

- Diffuse and specular light are filtered as one signal. Mirrors and
  polished metal smear in motion and keep noise longer. Splitting them needs
  Solari to output them separately, which it does not.
- Ordering against Bevy's atmosphere pass (`render_sky`, a private system)
  cannot be stated, so aerial perspective may be applied before or after the
  filter. Both orders give a correct picture; before is very slightly softer.
- Light seen through glass is denoised; the glass surface itself (drawn
  later) is not affected.
- No reset on a camera cut. Disocclusion is caught per pixel, so a cut costs
  a few frames of blur instead of ghosting.
- **Patent.** US 10,600,167 B2 ("Performing spatiotemporal filtering",
  NVIDIA, the SVGF authors, active, expiry estimated 2038) claims a temporal
  filter with back-projection and a same-surface check feeding later filters.
  The code here is written from the published papers and is ours, but the
  method is what that patent describes. This needs a decision before
  a release; the filter is one enum value and two files and can be left out
  of a build without touching anything else.

Result, looked at on both GPUs (`target/tmp/denoise/nv_svgf_*.png`,
`amd_svgf_*.png`): day and night are free of grain, with and without ReSTIR.
Without ReSTIR and without a denoiser the day view is grain and too dark; with
the filter it has the brightness of the Ray Reconstruction picture. Against
Ray Reconstruction it is a little softer in contact shadows and foliage keeps
a trace of grain. Reflections in motion were not examined.

## Against a path-traced reference (RTX 4090, 2026-12-09)

Every Solari state was compared with a converged path-traced picture of the
same camera: the capture plan's `reference = "pathtraced"` mode
(`docs/capture-plan.md`, "Path-traced reference"), at the same frozen
exposure, 8192 samples per pixel, compared with
`cargo xtask fidelity <reference> <candidate> --by-camera`. 4K
(3840x2160), Vulkan, metered exposure, cameras 0 (the Bookshop), 2 (Le
Paris Club) and 5 (the Bar).

FLIP against the reference (lower is closer), and FPS:

| State | Camera 0 | Camera 2 | Camera 5 |
|---|---|---|---|
| Raster | 0.309 / 151 | 0.603 / 178 | 0.583 / 172 |
| Solari, no denoiser, ReSTIR on | 0.178 / 50 | 0.164 / 37 | 0.197 / 36 |
| Solari, no denoiser, ReSTIR off | 0.246 / 79 | 0.133 / 55 | 0.219 / 58 |
| SVGF, ReSTIR on | 0.145 / 44 | 0.189 / 33 | 0.188 / 32 |
| SVGF, ReSTIR off | 0.145 / 60 | 0.188 / 47 | 0.188 / 49 |
| SVGF, ReSTIR off, XeSS Quality | 0.147 / 104 | 0.188 / 98 | 0.194 / 95 |
| SVGF, ReSTIR off, FSR 3.1 Quality | 0.149 / 93 | 0.186 / 85 | 0.192 / 81 |
| DLSS Ray Reconstruction, Quality, ReSTIR off | 0.140 / 77 | 0.216 / 69 | 0.188 / 69 |
| DLSS Ray Reconstruction, Performance, ReSTIR off | 0.140 / 109 | 0.214 / 101 | 0.189 / 61 |

- Solari is two to three times closer to the reference than raster, which
  has no bounced light.
- With a denoiser, ReSTIR changes the error by at most 0.002 and costs about
  a quarter of the frame rate. That confirms the defaults above (off for
  every denoiser).
- An upscaler at Quality adds at most 0.006, and Ray Reconstruction holds
  its error from Quality down to Performance.
- SVGF and Ray Reconstruction are level: Ray Reconstruction is a little
  closer on camera 0, SVGF on camera 2.
- On this GPU Solari is playable at 4K: SVGF or Ray Reconstruction with an
  upscaler runs at 95-109 FPS.

What the numbers do not measure:

- Leaves (alpha-masked) and glass are not in the ray-traced scene, so the
  reference sees through them while Solari's picture shows them. Part of
  every score is that, not Solari's error. Camera 5 is mostly opaque.
- The reference of camera 5 is not converged. Lit by small, very bright
  lamps, its mean brightness still rises about 10% per doubling of samples
  at 16384 (9.9, 11.3, 12.9, 14.4, 15.8, 17.0 of 255 from 512 to 16384), so
  scores there are against a picture that is still too dark. Cameras 0 and
  2 (sun and sky) are much less affected. A run to 131072 samples was
  started and stopped; it is open (below).
- One GPU, one API (Vulkan), still pictures. DLSS frame rates in a few cells
  are irregular and were not looked into.

Results: `.agentsync/results/lead/fidelity-1/` in the shared tree
(`cmp-solari-vs-pathtraced-4090.md`, `cmp-solari-dlss-vs-pathtraced-4090.md`,
`ref-convergence-cam5.md`, the plans `ref-4k.toml`, `cam5-convergence.toml`,
`cam5-long.toml`).

## Per machine

| Machine | Solari | DLSS-RR | SVGF | MetalFX Denoiser |
|---|---|---|---|---|
| RTX 3050 Ti, Vulkan | runs | runs (NVIDIA's own copy of the library; see above for shipping) | runs | not Apple, reason reported |
| RX 6850M XT, Vulkan | runs | "DLSS does not run here: ... is not an NVIDIA GPU" | runs | not Apple, reason reported |
| Either GPU, DX12 | does not run (wgpu 30 has no arrays of buffers on DX12) | reports Solari's reason | reports Solari's reason | reports Solari's reason |
| MacBook (A18 Pro), Metal | runs | not an NVIDIA GPU, reason reported | runs, with MetalFX after it | runs |
| RTX 4090, Vulkan | runs (4K, 2026-12-09) | runs | runs | not Apple, reason reported |
| BC-250 (Linux) | not tested yet | not an NVIDIA GPU | not tested | not Apple, reason reported |

The Mac was built from this tree (`cargo build --release -p bistro_demo`) and
run over SSH with a watchdog; no process was left there.

**Open on the Mac: only the sun lights the scene.** Lamps glow and light
nothing, and the shade gets no bounced or sky light, with every denoiser and
with none, with ReSTIR on and off. The same build on Vulkan has both. The
first Mac pictures of 2026-12-06 already show it (`mac_svgf2_tour.png` is a
street in the shade, nearly black); the view that was judged then was sunlit.
Switched off in turn without effect on 2026-12-06: auto exposure,
translucency, cloud shade, clouds, the atmosphere, glass and its
transmission step, the street's and the room's probes, the dining room, the
reduced scene profile, the upscaler, the metalness maps, flat materials. The
sun's direct light and its shadows are right, and so are sky reflections on
glossy surfaces, so rays and the acceleration structure work; what fails is
what needs a hit's mesh and material data (emissive triangles as lights,
the world cache's bounce). Not looked into further.

## What is left

- `nvngx_dlssd.dll` and its Linux library are fetched by `auto-install`
  since 2026-12-09; Ray Reconstruction on Linux has not run.
- The path-traced reference of camera 5 (the Bar): run it until the mean
  brightness stops rising (`cam5-long.toml`, 32768 to 131072 samples, about
  25 minutes at 4K on the RTX 4090), then score camera 5 again.
- Settings panel: done 2026-12-06 (Denoiser and ReSTIR rows, see
  `docs/bistro.md`, "Controls").
- Locking: done 2026-12-06. `RenderTargetPolicy` locks `dlss-rr` and `svgf`
  (`RenderTarget::Denoiser`); a locked DLSS also disables Ray Reconstruction.
- Solari on the A18 Pro lights with the sun only ("Per machine").
- Primary surface replacement for mirrors with Ray Reconstruction and the
  MetalFX denoiser.
- The fly-through comparison of ReSTIR on and off: done 2026-12-06 ("In
  motion").
- Ray Reconstruction with frame generation was not tried.
- RTX 4090: done 2026-12-09 (above). BC-250: SVGF and Solari not run yet.
- The MetalFX denoised scaler: done 2026-12-06 (section above).
- SVGF treats diffuse and specular light as one signal; splitting them needs
  a change in Solari's output.

## For the settings panel (main session)

Done 2026-12-06 as described here, with one difference: while DLSS RR runs
the anti-aliasing row is not shown at all, and the Upscaler quality row is
Ray Reconstruction's quality.

- A selector row "Solari denoiser" under Lighting, shown when lighting is
  Solari. Values from `SolariDenoiser::ALL`, names from `label()` (`Off`,
  `DLSS RR`, `SVGF`), each
  listed only where `SolariDenoiserReasons::supports(value)`; the reason
  string from `reason(value)` for the ones that are not.
- When the denoiser changes, set `features.solari_restir =
  denoiser.default_restir()`. A ReSTIR row of its own lets the player
  override it.
- While `active_solari_denoiser(..) == DlssRayReconstruction`, the
  anti-aliasing row should say that DLSS Ray Reconstruction does the
  upscaling: quality is `upscaler_quality`, and "no upscaler" means full
  resolution (DLAA). `effective_upscaler` in `denoiser.rs` is the rule.
- With `Svgf` nothing else changes: the selected upscaler or TAA runs after
  it.

## Edits in files this work did not own

All small and additive.

- `crates/bevy_render_targets/src/lib.rs`: `mod denoiser;`, `mod
  solari_denoise;` and `mod solari_svgf;` with their `cfg`s; `pub use
  denoiser::{active_solari_denoiser, SolariDenoiser, SolariDenoiserReasons};`
  `RenderFeatures::solari_denoiser` and its default; `denoiser::build(app);`
  after `solari::build(app)`.
- `crates/bevy_render_targets/src/upscaling.rs`: `sync_upscaler` takes
  `Option<Res<SolariDenoiserReasons>>`, asks `denoiser::effective_upscaler`
  for the technique and quality, and keeps the `RayReconstruction` marker on
  the camera.
- `crates/bevy_upscalers/src/lib.rs`: the `ray_reconstruction` module and its
  exports, type registration, `Has<RayReconstruction>` in the extract query,
  detection and the log line.
- `crates/bevy_upscalers/src/upscaling.rs`: `ray_reconstruction` in
  `ExtractedUpscaling` and in the rebuild key; the upscale system reads
  `RayReconstructionGuides` and waits (with one warning) while they are
  missing.
- `crates/bevy_upscalers/src/technique.rs`:
  `FrameGenSupport::dlss_ray_reconstruction`,
  `UpscalerStatus::dlss_ray_reconstruction`.
- `crates/bistro_demo/src/main.rs`: `solari_denoiser: cli.solari_denoiser()`
  and the ReSTIR default following the denoiser.
- `crates/bistro_demo/src/cli.rs`: `Cli::solari_denoiser()`.
- `crates/bistro_demo/src/bench.rs`: four fields in the result line;
  `lighting_reasons` became a tuple parameter with the denoiser reasons,
  because the system was at Bevy's limit of 16 parameters.

Not touched: `settings.rs`, the launcher, the root crate, the existing docs,
`build.rs`, `xtask`.

In files of this work: `solari.rs` sets `primary_di_samples` to 32 while
ReSTIR is off (see "SVGF with every upscaler").
