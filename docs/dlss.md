# DLSS

DLSS in this workspace is a hand-written binding to NVIDIA's NGX, in
`crates/bevy_upscalers/src/dlss/`. It runs DLSS Super Resolution, DLSS Frame
Generation and DLSS Ray Reconstruction, and it is one implementation for Vulkan
(Windows and Linux) and DirectX 12 (Windows): what a feature reads is passed by
name, and only creating, evaluating and releasing it differ.

No clang, no bindgen and no SDK headers are needed to build it. The few NGX
functions and structures the crate calls are declared by hand in `ffi.rs`, from
the headers of DLSS SDK 310.9.16, and everything feature specific goes through
named parameters.

This is the detail behind [`upscalers.md`](upscalers.md), which covers which
technique to choose and when. The Solari side of Ray Reconstruction, the guide
buffers, the denoiser selection and the measurements, is in
[`solari-denoising.md`](solari-denoising.md). For the project's own AO, see
[`cortao.md`](cortao.md).

State as of 2026-12-06. Super Resolution and Frame Generation are the validated
path; Ray Reconstruction is implemented and wired, and its validation is still
open (see "What is not done").

## What runs, and where

| Feature | NGX feature id | Runtime library | State here |
| --- | ---: | --- | --- |
| Super Resolution | 1 | `nvngx_dlss.dll` (`libnvidia-ngx-dlss.so.*`) | Vulkan and DirectX 12, validated on an RTX 4090 (historical) |
| Frame Generation | 11 | `nvngx_dlssg.dll` (`libnvidia-ngx-dlssg.so.*`) | Vulkan and DirectX 12, validated on the same machine, ×2 |
| Ray Reconstruction | 13 | `nvngx_dlssd.dll` (`libnvidia-ngx-dlssd.so.*`) | Implemented as a Solari denoiser; not yet validated on an RTX GPU |

The three are independent: each is there or not by itself, and a machine that
has Super Resolution but no Frame Generation is normal (Frame Generation is RTX
40 and newer, the other two RTX 20 and newer). Nothing else in the crate is
conditional on all three.

DLSS 4.5 is the models in SDK 310.9.16. Streamline is not used here: NGX is
called directly, so nothing wraps the device or the swapchain.

## Shape of the binding

| File | What it holds |
| --- | --- |
| `ffi.rs` | The NGX functions and structures, declared by hand. Sizes of the structures are asserted at compile time against a 64-bit C compiler's layout. |
| `ngx.rs` | NGX for a device: the application description, the capability parameters, `Feature`, the locks, and the mapping of result codes to plain reasons. |
| `params.rs` | Every parameter name, as a `&'static CStr`. `names!` keeps them in one place so a typo cannot become a silently unset parameter. |
| `super_resolution.rs` | Super Resolution and Ray Reconstruction: one NGX feature with two modes, because they differ only in the feature id and the inputs. |
| `frame_generation.rs` | Frame Generation: the matrices, the camera, and the several outputs of one evaluation. |
| `vulkan.rs` | Extension discovery before device creation, initialisation, recording, and describing textures to NGX. |
| `dx12.rs` | Initialisation, a small pool of command lists, and binding resources. |
| `libraries.rs` | Where `cargo run` finds the runtime libraries, and how a missing one is named. |
| `stub.rs` | A stand-in for NGX, compiled in tests and under `--cfg dlss_stub`. |

The public surface is small: `FrameGenSettings::with_dlss(project_id)`,
`DlssSettings` for the library paths and the data directory, `RayReconstruction`
and `RayReconstructionGuides` for Ray Reconstruction, and the availability flags
in `FrameGenSupport` and `UpscalerStatus`. Everything below is internal.

## Linking and loading

NGX is linked statically, and that is only a loader. The networks are in
separate libraries that are opened at run time, so the executable carries no
model data, and a machine without the libraries simply has no DLSS.

`build.rs` runs only when the `dlss` feature is on, and only for the two targets
NVIDIA ships libraries for: `windows/x86_64/msvc` links
`lib/Windows_x86_64/x64`, `linux/x86_64/gnu` links `lib/Linux_x86_64`. On
anything else it returns before setting `cfg(dlss)`, so the module is not
compiled at all and the technique is not offered, an Apple silicon build has no
DLSS path in it, not a disabled one.

On Windows the static library is `nvsdk_ngx_s` with a static CRT
(`crt-static` in the target features) and `nvsdk_ngx_d` otherwise; `advapi32`,
`user32` and `shell32` are linked alongside. On Linux it is `nvsdk_ngx` with
`stdc++` and `dl`. Under `DOCS_RS`, `cfg(dlss)` is still set so the module is
documented, but nothing is linked.

There are two ways to get the SDK:

- `DLSS_SDK` points at a checkout of <https://github.com/NVIDIA/DLSS>. The path
  is made absolute in the build script, because `rustc` does not run where the
  script does, and the library directory underneath it has to exist or the build
  stops with its path.
- The `auto-install` feature downloads the pinned tag `v310.9.16` from NVIDIA's
  repository. Only the files that are needed are fetched, each checked against a
  SHA-256 fixed in `build.rs`, downloaded to a `.part` file next to its
  destination and renamed into place, so neither an interrupted build nor two at
  once leaves half a file. It lands in `<target>/dlss-sdk/v310.9.16`, which every
  build of the workspace shares and `cargo clean` removes. `curl` does the
  fetching. NVIDIA's `LICENSE.txt` is downloaded with it; the SDK is used under
  that licence, and the runtime libraries are what a game ships.

Without either, the build stops with a message that names both options.

At run time the libraries are looked for in this order:

1. Next to the executable: where a shipped game puts them.
2. Every directory in `DlssSettings::library_paths`.
3. The SDK directory, and only when `CARGO_MANIFEST_DIR` is set: `DLSS_SDK` if the
   build had it, and `dlss-sdk/v310.9.16` under each ancestor of the executable,
   filtered to the ones that exist. This is what makes `cargo run` work with
   `auto-install`, and nothing else.
4. NVIDIA's own copy, wherever the driver keeps it. Only NGX knows about that
   one, which is why availability is asked of NGX and never inferred from a file.

Directories 2 and 3 are handed to NGX as a path list (`PathListInfo`), beside its
own places, which include the executable's. Nothing of the build machine is
compiled in: a path from there would both give away names and be one NGX loads
libraries from on players' machines, where somebody else may be able to create
it.

## Initialisation

`Ngx::new` is per device and per process, and refuses early:

- The adapter's vendor has to be NVIDIA (`0x10de`). Anything else gets
  "`<name>` is not an NVIDIA GPU".
- The project id has to be a UUID: five groups of 8, 4, 4, 4 and 12 hexadecimal
  digits, nothing else. NGX takes nothing else, and a bad one is reported as
  `FrameGenError::DlssProjectId` before any NGX call is made.

The project id is what NVIDIA knows the application by; the driver keys settings
and updates to it, so it is made up once and never changed.
`bevy_render_targets` exposes `DLSS_PROJECT_ID` for the demo, and an application
should replace it with its own. Alongside it NGX is told the engine type
(`ENGINE_TYPE_CUSTOM`, since Bevy is not one of its known engines), the crate
version as the engine version, and a data path for logs and caches, the
system's temporary directory unless `DlssSettings::data_path` says otherwise.

NGX's own log is routed into the application's: a C callback forwards each
message to `bevy_upscalers::ngx` at debug level, and NGX's other sinks are
disabled so nothing is written where nobody looks.

Then the backend decides the rest.

### Vulkan: extensions before the device exists

DLSS needs Vulkan extensions that have to be enabled when the instance and the
device are created, which is earlier than any render-world system runs. That is
why `FrameGenPlugin` has to be added before `DefaultPlugins`, and why the crate
installs two callbacks on Bevy's `RawVulkanInitSettings`:

- At instance creation, it asks NGX which instance extensions each of the three
  features wants
  (`NVSDK_NGX_VULKAN_GetFeatureInstanceExtensionRequirements`), keeps the ones
  the instance supports, and adds them.
- At device creation, it does the same with
  `NVSDK_NGX_VULKAN_GetFeatureDeviceExtensionRequirements`, checks them against
  the adapter's capabilities, and enables them.

Both queries go through `FeatureDiscoveryInfo`, which carries the project id,
the SDK version and the same common information as initialisation. The
extension names are copied and leaked: wgpu keeps them for the life of the
device, and a table in NVIDIA's driver may not live that long.

One extension needs more than a name. Buffer device addresses come with a
feature struct that has to be chained into `VkDeviceCreateInfo`, because wgpu
allocates memory that takes an address as soon as the extension is there. The
crate accepts either the KHR or the EXT spelling, queries whether the feature is
actually supported (Vulkan 1.1 or newer), refuses to enable both, and leaks the
struct: nothing else knows how long the driver reads it.

Super Resolution is the feature that decides whether DLSS is there at all; the
extensions of Frame Generation and Ray Reconstruction are enabled on top when
the system has them. The two flags that come out of this (`instance` and
`device`) are what `Ngx::new` checks. Without them it refuses with a message
that names the likely cause: the plugin was added after `DefaultPlugins`, so the
device exists and cannot be changed any more.

Initialisation itself is `NVSDK_NGX_VULKAN_Init_with_ProjectID`, given the raw
instance, physical device, device, and the two `vkGet*ProcAddr` pointers NGX
resolves its own entry points through.

### DirectX 12: the device is the interface

There are no extensions to ask for. `NVSDK_NGX_D3D12_Init_with_ProjectID` takes
the raw `ID3D12Device` out of `wgpu-hal`, and everything after that is resources
and command lists.

The app still has to do one thing before the device exists: set
`RenderPlugin::render_creation` to `bevy_upscalers::render_creation`. That
function creates the DX12 device itself when `backends` asks for DX12 without
Vulkan, and hands it to Bevy, including the `VALIDATION_INDIRECT_CALL` instance
flag that Bevy takes away in builds which can use DLSS, expecting Vulkan. It is
also where `WGPU_BACKEND=dx12` keeps working in a DLSS build, since Bevy
otherwise picks Vulkan wherever a Vulkan driver exists. If the device cannot be
created the error is logged and Bevy is left to its own choice.
`bevy_render_targets` wraps this as `render_creation()`.

### Capability parameters

Once initialised, `NVSDK_NGX_*_GetCapabilityParameters` gives one parameter map
that answers everything else: whether each feature is available, why not, how
many frames Frame Generation can make, and the callbacks that compute render
resolutions. It lives as long as the `Ngx`, and is destroyed with it; the last
feature holding the `Arc` shuts NGX down for the device.

### Where it happens

What is left happens once, at `RenderStartup`. `detect_dlss` builds the `Ngx`,
asks the three features, and keeps the `Arc` in `DlssContext` for every view that
wants an upscaler; the answers go into `FrameGenSupport` and `UpscalerStatus`,
which is what a settings menu reads.

The failure paths are separate on purpose. No `DlssSettings` at all is "DLSS is
not enabled in FrameGenSettings". A project id refused while the extensions were
being registered means there is no `DlssVulkan`, and the reason becomes "the
DLSS project id was refused at startup". An NGX that will not initialise on the
device is Super Resolution's reason, and Ray Reconstruction reports the same one,
since neither can run without it. Frame Generation keeps its own answer, because
a driver can have it when the others do not.

## Creating and running a feature

`Feature::new` is the same sequence for all three:

1. `AllocateParameters`, a map of its own for this feature.
2. `CreationNodeMask` and `VisibilityNodeMask` set to 1: one GPU node, the
   ordinary case. (NGX's multi-GPU node masks are not used here.)
3. The creation parameters, from a closure the caller passes: sizes, quality,
   flags, and for Ray Reconstruction its modes.
4. `CreateFeature`: `NVSDK_NGX_VULKAN_CreateFeature1` on Vulkan, which records
   into a command buffer of its own that is then submitted, and
   `NVSDK_NGX_D3D12_CreateFeature` on DirectX 12, which records into one of the
   crate's command lists and executes it.

`Feature::evaluate` takes the inputs as `Binding`s, a name, a texture, and
whether it is written, plus a closure for parameters that change every frame,
and a list of evaluations. The list matters for Frame Generation, which writes
several textures from one call: each entry carries the output and the parameters
that differ for it. Super Resolution and Ray Reconstruction pass exactly one.

On Vulkan everything is recorded into a fresh command buffer and returned for
the caller to submit; on DirectX 12 the contract is the other way round, and
`executes()` says which. `Drop` waits for the device (and for the command lists)
before releasing the feature and destroying its parameters: NGX wants nothing of
it still in flight.

### What `executes()` costs the frame

On Vulkan a feature adds a command buffer, so it sits in the frame like any other
work. On DirectX 12 it runs when it is called, and everything before it has to
have been submitted; wgpu does not let anything else record into its command
lists either. So the DLSS upscale is deferred: `upscale` records the transitions
and stores its inputs, and `upscale_deferred`, after Bevy's `ApplyDeferred`, so
that the view's commands are complete, submits what wgpu has queued and then
calls NGX. NGX records into one of the crate's own lists, closes it, executes it
on wgpu's queue and signals a fence; recording the frame goes on afterwards. FSR
4 and XeSS are deferred along the same path, because their APIs have the same
shape.

## Super Resolution

Super Resolution reads colour, depth and motion vectors at the render
resolution, and writes the output resolution. The render resolution is not
computed here: NGX is asked, because the library decides what a quality means
for its current models.

### Sizes and quality

`DLSSOptimalSettingsCallback` is fetched from the capability parameters and
called with `Width`, `Height` (the output size) and `PerfQualityValue`; the
answer is read from `OutWidth` and `OutHeight`. A zero means the library does
not offer that quality, which is reported rather than rounded around. `RTXValue`
is set to 0 first because some older libraries expect it.

| `UpscalingQuality` | `PerfQualityValue` |
| --- | ---: |
| `Performance` | 0 |
| `Balanced` | 1 |
| `Quality` | 2 |
| `UltraPerformance` | 3 |
| `NativeAa` | 5 |

`NativeAa` skips the query altogether and renders at the output size: it is DLSS
at native resolution, so there is nothing to scale.

The quality also decides the jitter: `jitter_phase_count()` is
`ceil(8 × (output / render)²)`, NVIDIA's recommendation of eight samples per
output pixel, and the camera's `TemporalJitter` walks a Halton sequence that
repeats after that many frames. The same pass sets `MipBias` to
`log2(render / output) - 1` and gives the view a `MainPassResolutionOverride` of
the render size, so Bevy's main pass runs at the resolution DLSS asked for.

### Creation parameters

| Parameter | Value |
| --- | --- |
| `Width`, `Height` | The render size, from the query above |
| `OutWidth`, `OutHeight` | The output size |
| `PerfQualityValue` | From the quality, as above |
| `DLSS.Feature.Create.Flags` | `IsHDR`, `MotionVectorsLowRes`, `DepthInverted`, `AutoExposure` |
| `DLSS.Enable.Output.Subrects` | 0: the whole output texture |

The flags are what this renderer's inputs are:

- `IsHDR`: the colour is the HDR view target, not tonemapped.
- `MotionVectorsLowRes`: the motion vectors are at the render resolution, not
  the output's.
- `DepthInverted`: Bevy renders with reverse-Z, so the depth is passed as it is
  and flagged rather than converted.
- `AutoExposure`: DLSS estimates exposure from the colour; the crate does not
  compute one.

### Per frame

| Parameter | Value |
| --- | --- |
| `Color`, `Depth`, `MotionVectors` | The view's textures at the render resolution |
| `Output` | The output texture, written |
| `Jitter.Offset.X`, `Jitter.Offset.Y` | The camera's sub-pixel offset, in render-resolution pixels |
| `MV.Scale.X`, `MV.Scale.Y` | `-render_size`: Bevy's motion vectors are in texture coordinates and point backwards |
| `Sharpness` | 0: no DLSS sharpening (unlike FSR, which has RCAS) |
| `Reset` | 1 when the view asks for it (a camera cut), and on the first frame of a freshly built upscaler |
| `DLSS.Render.Subrect.Dimensions.Width`, `.Height` | The render size |
| `DLSS.Pre.Exposure`, `DLSS.Exposure.Scale` | 1.0, with auto exposure on |
| `FrameTimeDeltaInMsec` | The camera's frame delta |

Bevy writes motion vectors as how far a pixel came, in texture coordinates;
multiplying by `-render_size` turns that into the way back to the previous
frame, in pixels, which is what DLSS's scale means. The negation is the same
one every other technique in the crate uses, so a change to it would be visible
in all of them at once.

Before the evaluation the textures are moved into the states NGX expects:
inputs readable by shaders, outputs writable (`transition` on a command
encoder, submitted first). On Vulkan the texture views and the `wgpu::Texture`
clones are kept alive until the submission that uses them has completed
(`on_submitted_work_done`); on DirectX 12 they are held by the command list
until its fence passes. wgpu knows nothing about NGX touching these textures, so
nothing else would keep them alive.

## Frame Generation

Frame Generation runs on the finished picture, after tonemapping and
post-processing, in `R8G8B8A8_UNORM`, and writes one texture per generated
frame. It is created for a window rather than for a view.

### Creation parameters

| Parameter | Value |
| --- | --- |
| `Width`, `Height` | The output (backbuffer) size |
| `DLSSG.BackbufferFormat` | The API's own `R8G8B8A8_UNORM`: 37 for Vulkan, 28 for DXGI |
| `DLSSG.InternalWidth`, `DLSSG.InternalHeight` | The render size |
| `DLSSG.DynamicResolution` | 0 |

The backbuffer format is the format of `present::Frame`, so Frame Generation is
given an LDR picture and `DLSSG.ColorBuffersHDR` is 0: HDR frame generation is
not attempted.

### Per frame

The five matrices are the delicate part. NGX wants row-major matrices that row
vectors are multiplied with from the left, which is glam's column-major memory
layout taken number by number, so the arrays are passed as they are.
`ClipToPrevClip` and `PrevClipToClip` are built through the world, one step each
way, rather than by inverting each other, so that neither one's rounding is
added to the other's:

```text
clip_to_previous = previous_clip_from_world * inverse(clip_from_world)
previous_to_clip = clip_from_world * inverse(previous_clip_from_world)
```

The rest is the camera, spelled out: position, up, right and forward from
`world_from_view` (forward is `-z`), near, far, vertical field of view, aspect
ratio from the output size, and a pinhole offset of 0. `ClipToLensClip` is the
identity: nothing here models lens distortion. The jitter is converted
to clip space, two units wide, Y up, as `jitter × 2 / size` with the Y sign
flipped. Motion vectors are scaled as for Super Resolution, and
`DLSSG.MvecInvalidValue` is `f32::MAX`, which says every motion vector is valid;
the crate writes no sentinel. `DLSSG.MinRelativeLinearDepthObjectSeparation` is
40. Depth is flagged inverted, camera motion is included, and the
sub-rect sizes are the render size for depth and motion vectors and the output
size for the HUD-less frame. `DLSSG.BackbufferFrameID` is the frame counter.

`DLSSG.Reset` follows the same flag as the upscaler's. `NotRenderingGameFrames`,
`MenuDetectionEnabled`, `MvecDilated`, `MvecJittered`, `OrthoProjection` and
`AutomodeOverrideReset` are all set explicitly rather than left to a default:
0, 0, 0, 0, 0, 0.

### Several outputs

One evaluation writes every generated frame: `DLSSG.MultiFrameCount` is the
number of outputs and `DLSSG.MultiFrameIndex` is 1-based, so the second
generated frame of a pair is index 2. The capability parameters answer
`DLSSG.MultiFrameCountMax`, which may be absent; `Ngx::generated_frames` then
reports 1.

How many are actually asked for is the engine's decision:
`FrameGenSupport::max_multiplier` allows 4 for DLSS and 2 for FSR, and the
presenter takes `generated_frames().min(outputs.len())`. Multi frame generation
is wired through NGX's count and index parameters; what has been measured is
×2 on an RTX 4090, and x3 and x4 are untested.

### Ordering, and a texture wgpu would clear

On DirectX 12 the evaluation executes immediately, so everything recorded before
it has to be submitted first: `generate` submits the transition pass, then calls
NGX, which records into its own command list, closes it, executes it on wgpu's
queue and signals a fence. On Vulkan the transitions and NGX's commands are
submitted together, in that order.

Frame Generation writes textures that wgpu never sees written. wgpu initialises
a texture before its first use, which would wipe the first generated frame, so
the crate clears each output itself the first time it meets it, and remembers
up to 32 of them, because a resized window leaves its old ones behind.

The HUD-less frame (`DLSSG.HUDLess`) is optional. It is how `protect_ui` keeps
the interface still: the finished picture without the UI is copied for NGX, so
that the UI stays where it is instead of moving with the picture behind it.

## Ray Reconstruction

Ray Reconstruction is Super Resolution that denoises a ray-traced picture on the
way. It is the same NGX sequence with feature id 13, the same sizes and quality
handling (through `DLSSDOptimalSettingsCallback`, which Ray Reconstruction has
of its own), and four more textures.

| Creation parameter | Value | Why |
| --- | --- | --- |
| `DLSS.Denoise.Mode` | 1 (`DLUnified`) | The one mode there is |
| `DLSS.Roughness.Mode` | 1 (`Packed`) | Roughness is the alpha of the normal guide |
| `DLSS.Use.HW.Depth` | 1 (`HW`) | The depth buffer as it is, not a linear depth |

| Input | Format | What it is |
| --- | --- | --- |
| `DLSS.Input.DiffuseAlbedo` | `Rgba8Unorm` | What the surface reflects diffusely |
| `DLSS.Input.SpecularAlbedo` | `Rgba8Unorm` | What it reflects specularly towards the camera |
| `GBuffer.Normals` | `Rgba16Float` | World-space normal, perceptual roughness in alpha |
| `GBuffer.SpecularMvec` | as the motion vectors | How what a mirror shows moved; the surface's own vectors when there is none |
| `GBuffer.Roughness` | n/a | Not bound: packed into the normals, so the parameter is left empty |

The guides are the renderer's knowledge, not this crate's. `bevy_upscalers`
only defines `RayReconstructionGuides` (one texel per pixel of the resolution
the view renders at) and reads it when the view has the `RayReconstruction`
marker; whoever owns the G-buffer fills it every frame before the upscale.
`bevy_render_targets` does that from Bevy's deferred G-buffer in
`solari_denoise.rs`. The component also carries a roughness texture of its own,
which MetalFX wants apart from the normals; DLSS does not read it. Without
guides the evaluation is refused with "DLSS Ray Reconstruction was given no
guide buffers" rather than falling back to Super Resolution; in the demo the
upscale waits for them, with one warning.

Ray Reconstruction and Super Resolution never run on the same view: Ray
Reconstruction is an upscaler, so it takes the upscaler's place while it runs.
`denoiser::effective_upscaler` is the rule, `upscaler_quality` is its quality,
and an upscaler of `Off` means full resolution.

### The library, and what a missing one says

Ray Reconstruction needs `nvngx_dlssd.dll`, which the SDK copy that
`auto-install` fetches does not contain: `build.rs` never asked for it. Nothing
depends on the file to build or to run. NGX is asked whether the feature is
available, and if it says yes, Ray Reconstruction runs, whoever brought the
library, on the development laptop that is the copy NVIDIA's driver service
downloaded.

If NGX says no and the file is neither next to the executable nor in a directory
NGX was told of, the reason is "runtime not found: nvngx_dlssd.dll"
(`libnvidia-ngx-dlssd.so` on Linux), which is more use than NGX's own "its
library is probably missing". If the file is there and NGX still says no, NGX's
reason stands. If NGX says yes, nobody looks for the file at all. All three cases
are unit tested; the one where NGX says no with the file present could not be
produced on the development laptop without removing NVIDIA's copy.

For shipping, `scripts/fetch_vendor_sdks.ps1` fetches the DLL into `vendor/`
with the other two and `cargo xtask dist` packages it from there. Linux is not
covered by that script.

## Textures, states and lifetimes

NGX takes raw images, so each binding is described for it:

- **Vulkan**: a `NVSDK_NGX_Resource_VK` built from the texture's view, image and
  format (through `adapter.texture_format_as_raw`, so wgpu's format becomes the
  Vulkan enum), one mip level, one layer, colour aspect, and a read-write flag
  for outputs. The view has to live as long as the GPU uses the resource, which
  is why the views travel with the command buffer. `as_hal` holds a lock, so a
  texture and its view are described one at a time.
- **DirectX 12**: `NVSDK_NGX_Parameter_SetD3d12Resource` with the raw resource.
  The command list that uses it keeps it alive; the crate holds the `wgpu::Texture`
  clones until the list's fence passes.

States are wgpu's business, not NGX's, so the crate transitions them before the
evaluation: inputs to `RESOURCE`, outputs to `STORAGE_READ_WRITE`. On Vulkan
NGX's commands go into a command buffer of their own, never into one wgpu is
still recording into: NGX leaves state behind (pipelines, descriptor sets)
that wgpu would not know about in a buffer it went on recording.

## Threading

NGX is not thread safe, and a process initialises it once per device. Two locks
keep that true:

- `NGX`, a process-wide mutex held by every call into NGX. Poisoning is ignored
  rather than propagated: a panic elsewhere does not make NGX unusable.
- One mutex per `Ngx` for its state: the capability parameters, and on DirectX
  12 the command lists.

`Locked` holds both and derefs to the state, so no path can take one without the
other, and no path can call into NGX without both. The raw pointers inside are
declared `Send` and `Sync` with the reason written next to them: they are only
used under those locks.

Dropping a feature or an `Ngx` waits for the device first
(`PollType::wait_indefinitely`), and on DirectX 12 for the command lists as
well, before releasing anything.

## Errors and availability

An NGX call returns a `NVSDK_NGX_Result`, which is 1 for success and
`0xBAD00000 + n` for a failure. `check` maps it to
`FrameGenError::Dlss { what, code, reason }`, where `what` is the operation in
words and `reason` is a sentence a user can act on:

| Code | Reason given |
| ---: | --- |
| 0 | failed |
| 1 | not supported by this system, GPU or graphics API |
| 7 | NGX is not initialised |
| 11 | the feature could not be initialised, its library is probably missing |
| 12 | the driver or the feature's library is out of date |
| 13 | out of video memory |
| 17 | NVIDIA restricts the feature for this application |

The rest of the range is mapped the same way; there are no silent failures and
no bare codes in a log.

Availability is asked of the device and the runtime, never read from a GPU's
name. For each feature the capability parameters are asked
(`SuperSampling.Available`, `FrameGeneration.Available`,
`SuperSamplingDenoising.Available`), and if the answer is no, the matching
`FeatureInitResult` says why. An absent result means the library was not found,
and is mapped to code 11 rather than reported as a blank. Those answers become
`FrameGenSupport`, `UpscalerStatus` and, for Solari, `SolariDenoiserReasons`.

Everything else is a `DlssUnavailable(String)` with the reason in it: not an
NVIDIA GPU, not Vulkan or DirectX 12, the Vulkan device without the extensions,
a quality the library does not offer, or Ray Reconstruction without its guides.

## Testing without an NVIDIA GPU

`stub.rs` takes NGX's place in unit tests and in anything built with
`RUSTFLAGS="--cfg dlss_stub"`. It answers the capability queries, remembers what
was set, and copies where NGX would run a network: Super Resolution scales its
input, Frame Generation repeats the rendered frame.

That exercises everything around the networks, creating features, describing
textures, the states they are in, the order of what goes to the GPU, and the
values of every parameter. What it cannot show is what the networks make of their
parameters, or whether the picture is right.

The GPU-side tests run only where a device of the right backend exists and
return early otherwise, so the suite passes on a machine with neither API:

| Test | What it holds |
| --- | --- |
| `command_lists_are_executed_and_reused` | DirectX 12 lists are reset, closed and reused; after 41 executions the fence is at 41, and a failed call leaves its list usable |
| `commands_of_others_are_recorded_and_submitted` | Vulkan recording into a wgpu command buffer, and a failing call reported |
| `what_commands_use_lives_until_the_gpu_is_done` | The keep-alive, including a command buffer that is never submitted |
| `buffer_addresses_come_with_their_feature` | The buffer-device-address struct is chained once, and never for both spellings |
| `textures_are_described_as_they_are` | Format, size and flags of a described texture |
| `ray_reconstruction_reads_the_guides` | Feature 13, the three modes, and that the roughness parameter is left empty |
| `frame_generation_fills_every_output` | Every output of a multi-output evaluation is written |
| `matrices_take_a_point_back_to_where_it_was` | `ClipToPrevClip` and back, through the world, as NGX multiplies |
| `project_ids`, `errors_have_reasons`, `paths_end_in_nul_and_survive_a_move` | The argument checks, the reason table, and that the path pointers stay valid |

## Using it

```rust
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy_upscalers::prelude::*;

App::new()
    // Before DefaultPlugins: DLSS takes part in device creation.
    .add_plugins(FrameGenPlugin::new(FrameGenSettings::with_dlss(
        "your-own-stable-uuid",
    )))
    .add_plugins(DefaultPlugins.set(RenderPlugin {
        // Required for DLSS on DirectX 12.
        render_creation: bevy_upscalers::render_creation(default()),
        ..default()
    }))
    .run();
```

The camera needs `Msaa::Off`, `DepthPrepass`, `MotionVectorPrepass`, `Hdr` and
`TemporalJitter` (the jitter offset is filled in by the crate), and it must have
no viewport, with an output at least 32 pixels each way; anything else renders at
full resolution with one warning. In `bevy_render_targets`, TAA is removed while
an upscaler runs: two temporal filters in a row are worse than either. Ray
Reconstruction additionally needs the `RayReconstruction` marker and
`RayReconstructionGuides` in the render world, as described above.

The crate's `examples/showcase.rs` is the quickest test bed, and
`FrameGenSupport` is what a settings menu should list techniques from.

## What is not done

- **Ray Reconstruction has not run on a fast RTX GPU.** It runs on an RTX 3050
  Ti laptop, with day and night pictures and frame times in
  `docs/solari-denoising.md`, which is where its cost was measured. Quality and
  cost on an RTX 4090 are still open.
- **`nvngx_dlssd.dll` is not fetched by the build.** `auto-install` does not
  download it and `build.rs` does not ask for it, so a machine without NVIDIA's
  driver copy has no Ray Reconstruction unless the file is placed next to the
  executable or in `library_paths`. Linux is not covered by the fetch script at
  all.
- **Ray Reconstruction with Frame Generation was not tried.**
- **Primary surface replacement for mirrors** is missing from the guide pass:
  Ray Reconstruction is told about the mirror, not about what the mirror shows.
- **Multi frame generation** is not in the validation record. The binding and
  the multiplier table allow up to ×4; the support matrix lists it as wired, up to ×4;
  only ×2 is measured.
- **DLSS 5 is not started.** It is not a replacement for 4.5 here: the pinned
  SDK 310.9.16 and this binding stay as they are. Section 16 of
  [`remaining-work.md`](remaining-work.md) says what to check on the RTX 4090
  first, whether the driver exposes it, and whether it arrives as an NGX
  feature or as Streamline only.
- **Exposure is fixed at 1.0** with auto exposure on: DLSS estimates it from the
  colour, and nothing here reads a camera exposure value.

## Sources

- `crates/bevy_upscalers/src/dlss/`: `ffi.rs`, `ngx.rs`, `params.rs`,
  `super_resolution.rs`, `frame_generation.rs`, `vulkan.rs`, `dx12.rs`,
  `libraries.rs`, `stub.rs`
- `crates/bevy_upscalers/build.rs`, `src/settings.rs`, `src/render_creation.rs`,
  `src/ray_reconstruction.rs`, `src/upscaling.rs`, `src/camera.rs`
- `crates/bevy_render_targets/src/denoiser.rs`, `src/solari_denoise.rs`,
  `src/lib.rs` (`DLSS_PROJECT_ID`, `render_creation`)
- [`upscalers.md`](upscalers.md), [`solari-denoising.md`](solari-denoising.md),
  [`support_matrix.md`](support_matrix.md),
  [`remaining-work.md`](remaining-work.md), "Platform work"
- DLSS SDK: <https://github.com/NVIDIA/DLSS>
