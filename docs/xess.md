# XeSS

State on 2026-12-06. Bevy 0.20.1, wgpu 30, Intel XeSS SDK 3.0.2. Windows only,
on DirectX 12 and Vulkan.

XeSS super resolution is the one upscaler here with no WGSL fallback and no
shim: `crates/bevy_upscalers` loads Intel's signed `libxess.dll` at run time,
declares the entry points it uses by hand, and hands the runtime the raw
DirectX 12 and Vulkan objects that wgpu created. This document covers that
binding, the two backends, what the runtime is given each frame, and where it
stops.

## What is wired

| Item | Value |
| --- | --- |
| Runtime | `libxess.dll` from the XeSS 3.0.2 SDK: provisioned by the build on Windows x64 (`auto-install`), shipped by the developer next to the game |
| APIs | DirectX 12, and Vulkan on Windows (added 2026-12-05) |
| Feature | `xess`, off by default; `full` and `bistro_demo` turn it on |
| Paths | XMX on Intel Arc, DP4a on anything else with Shader Model 6.4 |
| Frame generation | none: XeSS-FG and XeLL are in the SDK and not wired |
| Quality modes | Ultra Performance, Performance, Balanced, Quality, Native AA |
| History reset | on camera cuts, on a rebuilt context, on the first frame after it did not run |
| Validated on | Iris Xe (driver 32.0.101.7095), RX 6850M XT, RTX 3050 Ti |

`xessGetVersion` reports **2.0.2** for the 3.0.2 SDK's runtime. The log line
and the benchmark's `xess_version` field carry what the runtime says, not the
SDK's number.

## Where it sits

| File | What it does |
| --- | --- |
| `src/xess.rs` | finds and loads the DLL, holds the entry points, creates the context, runs a DirectX 12 frame |
| `src/xess/vulkan.rs` | hooks instance and device creation, creates the Vulkan context, records a frame |
| `src/native.rs` | DirectX 12 command lists for vendor upscalers, submitted on wgpu's queue |
| `src/render_creation.rs` | creates the DX12 device itself in builds where Bevy would otherwise choose Vulkan |
| `src/inputs.rs` | the render-resolution colour, depth and motion vector copies XeSS reads |
| `src/upscaling.rs` | quality, jitter phases, reset, and where a native frame is executed |

The crate has no XeSS code in a build without the feature: `libloading`, `ash`,
the `windows` crate and Bevy's `raw_vulkan_init` are all optional dependencies
of `xess`. A build without it contains no Intel code and no reference to
`libxess.dll`.

## Loading the runtime

`find_dll` (`crates/bevy_upscalers/src/runtime_dll.rs`) looks in this order,
and takes the first that exists:

1. `BEVY_RENDER_TARGETS_XESS_DLL`, if it names a file. The older name `CORTAO_XESS_DLL` still works, with a deprecation warning.
2. `libxess.dll` next to the executable.
3. `libxess.dll` in the working directory.
4. `$CARGO_MANIFEST_DIR/target/runtime/libxess.dll`, for `cargo run`.
5. With `auto-install`, the copy the build provisioned:
   `<target>/vendor-runtimes/XeSS_SDK_3.0.2/libxess.dll`, looked for in the
   folders above the executable (up to
   six, enough for cargo's test programs), and taken only when its SHA-256
   is the pinned one; it is then kept open, unwritable, for the life of the
   process.

### Provisioned at build time

The `xess` feature of `bevy_render_targets` (and so of `bistro_demo`, where it
is on by default) turns on `bevy_upscalers/auto-install`. On Windows x64 the
build script of `bevy_upscalers` then downloads Intel's XeSS SDK 3.0.2
archive (77 MB, from Intel's GitHub release), checks its SHA-256, takes only
`bin/libxess.dll` out of it, checks that too, and caches it in
`<target>/vendor-runtimes/XeSS_SDK_3.0.2/`; the archive is deleted. Later
builds find the file there and download nothing; `cargo clean` removes it,
and a deleted file comes back with the next build. The pins are in
`crates/bevy_upscalers/src/runtime_pins.rs`, the same as in
`scripts/fetch_vendor_sdks.ps1`. By building with the feature you accept
Intel's licence for the file.

No path of the build machine is compiled into the game: the cache is found
from where the executable is, as cargo lays the target directory out. A game
moved out of the target directory needs the DLL next to it, which is what
`cargo xtask dist` does (it takes it from the cache too).

Without the network, put `XeSS_SDK_3.0.2.zip` in that folder by hand and
build again, or set `BEVY_UPSCALERS_NO_RUNTIME_DOWNLOAD` to build without
provisioning (the game then reports the runtime missing unless it is deployed
some other way). `cargo xtask dist --xess-sdk <dir>` (or `XESS_SDK`) still
takes the DLL from an extracted SDK, and `scripts/stage_vendor_runtimes.ps1`
still copies one from `vendor/` next to development builds.

A missing runtime is not reported like a GPU that cannot run XeSS: the
status carries `xess_runtime_missing`, and the benchmark writes the reason as
`upscaler_failed` with `upscaler_missing_runtime: true` instead of
`upscaler_unavailable` (see "Failure modes").

`libloading` opens the library and the exports are resolved once. Three of
them are required and their absence fails the whole load: `xessDestroyContext`,
`xessGetInputResolution`, `xessSetVelocityScale`. `xessGetVersion` and
`xessIsOptimalDriver` are optional (both exist in 3.0.2). The DirectX 12 and
Vulkan export sets are each optional and resolved separately, so a runtime
that had only one of them would still be usable on that API.

### The FFI surface

The declarations follow `xess_d3d12.h` and `xess_vk.h` and are `#[repr(C)]`.
Every `xess_result_t`, quality setting and flag is a 4-byte integer here, which
is what MSVC makes of C's enums, and the entry points are `extern "system"`.

| Export | Used for |
| --- | --- |
| `xessD3D12CreateContext(device, &context)` | DirectX 12 context |
| `xessVKCreateContext(instance, physical_device, device, &context)` | Vulkan context |
| `xessD3D12Init` / `xessVKInit` | one init call per context |
| `xessD3D12Execute` / `xessVKExecute` | one frame |
| `xessGetInputResolution(context, &output, quality, &input)` | the render size to use |
| `xessSetVelocityScale(context, x, y)` | motion vectors from UV to pixels |
| `xessIsOptimalDriver(context)` | the old-driver warning |
| `xessGetVersion(&version)` | 2.0.2, as above |
| `xessVKGetRequiredInstanceExtensions` and the two device ones | what the Vulkan device must be created with |

`xess_d3d12_init_params_t` and `xess_vk_init_params_t` have the same layout (D3D12 pointers where Vulkan has handles, all null here), so one struct serves
both. The SDK packs them to 8 bytes, which is their natural alignment on
x86-64, so `#[repr(C)]` lays them out identically; `xess_coord_t` is an alias
of `xess_2d_t`, two `uint32_t`s, which is why the bases are declared as
`Xess2d`. The fields, and what the integration puts in them:

| Field | Value |
| --- | --- |
| `output_resolution` | the camera's viewport |
| `quality_setting` | `100` Ultra Performance, `101` Performance, `102` Balanced, `103` Quality, `106` Native AA |
| `init_flags` | `1 << 1`, `XESS_INIT_FLAG_INVERTED_DEPTH`, because Bevy publishes reverse-Z |
| `creation_node_mask`, `visible_node_mask` | `0` |
| `temp_buffer_heap`, `buffer_heap_offset` | null, `0` |
| `temp_texture_heap`, `texture_heap_offset` | null, `0` |
| `pipeline_library` | null |

No caller-provided scratch heaps or pipeline library: the header says a null
heap means the runtime allocates the storage internally, which is what
happens here. The execute params carry the four texture handles, jitter,
exposure, reset, the input size, six `xess_2d_t` bases (all zero) and, on
DirectX 12, a descriptor heap (null).

### Init flags

XeSS 3 offers nine init flags. Exactly one is set:

| Flag | Set | Because |
| --- | --- | --- |
| `XESS_INIT_FLAG_INVERTED_DEPTH` (`1 << 1`) | yes | Bevy publishes reverse-Z, with 1 at the near plane |
| `XESS_INIT_FLAG_HIGH_RES_MV` (`1 << 0`) | no | motion vectors are at the render resolution, like colour and depth, which is also why depth is required |
| `XESS_INIT_FLAG_EXPOSURE_SCALE_TEXTURE` (`1 << 2`) | no | no exposure texture is given |
| `XESS_INIT_FLAG_RESPONSIVE_PIXEL_MASK` (`1 << 3`) | no | no mask is given |
| `XESS_INIT_FLAG_USE_NDC_VELOCITY` (`1 << 4`) | no | velocities stay in texture space, scaled to pixels |
| `XESS_INIT_FLAG_EXTERNAL_DESCRIPTOR_HEAP` (`1 << 5`) | no | XeSS makes its own heap on DirectX 12 |
| `XESS_INIT_FLAG_LDR_INPUT_COLOR` (`1 << 6`) | no | the input is HDR scene colour |
| `XESS_INIT_FLAG_JITTERED_MV` (`1 << 7`) | no | the prepass' vectors come from the camera transforms, not the jittered projection |
| `XESS_INIT_FLAG_ENABLE_AUTOEXPOSURE` (`1 << 8`) | no | Bevy's auto exposure runs after the upscale |

Result codes are turned into their names for the log: `XESS_RESULT_SUCCESS`,
the two warnings, and `UNSUPPORTED_DEVICE` (-1), `UNSUPPORTED_DRIVER` (-2),
`UNINITIALIZED` (-3), `INVALID_ARGUMENT` (-4), `DEVICE_OUT_OF_MEMORY` (-5),
`DEVICE` (-6), `NOT_IMPLEMENTED` (-7), `INVALID_CONTEXT` (-8),
`OPERATION_IN_PROGRESS` (-9), `UNSUPPORTED` (-10), `CANT_LOAD_LIBRARY` (-11),
`WRONG_CALL_ORDER` (-12).

### The availability probe

`FrameGenPlugin` asks the device, not the GPU's name. `available()` creates a
real context at 64x64 output and Quality, reads the version, drops the
context, and returns either the version or the reason the context could not be
created. That answers `FrameGenSupport::xess` for the settings panel and
`UpscalerStatus::xess` for the reason shown when it is off. It is also where
an old driver is found before a camera exists: `xessIsOptimalDriver` returning
`XESS_RESULT_WARNING_OLD_DRIVER` logs a warning and lets XeSS run.

## DirectX 12

The context is created on the raw `ID3D12Device` that wgpu-hal made:

```text
device.as_hal::<Dx12>() -> raw_device() -> xessD3D12CreateContext
```

Then `xessD3D12Init` with the params above, `xessGetInputResolution` for the
render size (XeSS chooses it; the crate does not compute a ratio), and
`xessSetVelocityScale(-w, -h)` in that render size's pixels.

A frame has three steps:

1. `prepare` records only barriers, in a wgpu encoder of its own: colour, depth
   and motion vectors to `RESOURCE`, the output texture to `STORAGE_READ_WRITE`.
   That is the `NON_PIXEL_SHADER_RESOURCE` and `UNORDERED_ACCESS` the header
   asks for, in wgpu's terms.
2. `upscale` defers the execution: `upscale_deferred` calls `commands.flush()`,
   which submits wgpu's command buffers recorded for the view so far.
3. `evaluate` records `xessD3D12Execute` into a command list of its own and
   executes it on wgpu's queue (`native::CommandLists`).

A list of its own is not a choice. wgpu hands out no command lists, and XeSS
leaves pipelines and descriptor sets bound that wgpu would not know about, so
sharing one is not possible. `CommandLists` keeps a small pool: a list whose
fence has passed has its allocator and list reset and is reused, otherwise a
new pair is made. The four textures are held until the fence passes, and
`Drop` waits for the fence before `xessDestroyContext`, so nothing the runtime
still reads is destroyed.

The consequence for the frame is a submission in the middle of rendering: the
upscale is a queue submission that must sit after everything recorded before
it and before everything after it. That is the same shape as the DLSS
DirectX 12 path.

### Getting a DirectX 12 device at all

Bevy's `raw_vulkan_init`, which XeSS needs on Vulkan, makes Bevy render with
Vulkan wherever a Vulkan driver exists, whatever `WgpuSettings::backends` or
`WGPU_BACKEND` says. `render_creation` exists for that: given
`backends: Some(Backends::DX12)` with Vulkan left out, it creates the DX12
instance, adapter and device itself and returns `RenderCreation::manual`. It
also restores `VALIDATION_INDIRECT_CALL`, which Bevy takes away in builds that
can use DLSS and which DX12 needs for correct indirect draw instances. If that
fails, the error is logged and Bevy is left to its own choice.

## Vulkan

XeSS asks for device extensions and features that only exist while the device
is being created, so the plugin hooks Bevy's raw Vulkan initialisation. That is
why `FrameGenPlugin` must be added **before** `DefaultPlugins`; a context
created later reports "the Vulkan device was not created with what XeSS needs
(add FrameGenPlugin before DefaultPlugins)".

### Instance

`add_create_instance_callback` asks
`xessVKGetRequiredInstanceExtensions` for its list and compares it with
`enumerate_instance_extension_properties`. If any is missing, the reason is
stored and no extension is added. The same call returns the lowest
`VkApplicationInfo::apiVersion` the runtime accepts (Vulkan 1.1 in Intel's
developer guide). wgpu-hal fills that field itself after the callback, with
1.3 (1.0 on a 1.0 loader), so the callback compares and, if the runtime wants
more, stores "XeSS needs Vulkan X.Y and the instance is created for 1.3"
rather than letting `xessVKCreateContext` fail later. If all are there, each is pushed unless
already present. Everything the module's own notes list for the two GPUs here
is on the device side, so in practice this callback adds nothing and the device
callback below is where the work is.

### Device

`add_create_device_callback` asks `xessVKGetRequiredDeviceExtensions` and
`xessVKGetRequiredDeviceFeatures`. The extension names are checked against the
adapter, and the feature chain is read structure by structure:

| Structure | Field | Enabled by |
| --- | --- | --- |
| `PHYSICAL_DEVICE_FEATURES_2` | core Vulkan 1.0 bits, notably `shaderStorageImageWriteWithoutFormat` | `device_features.core_mut()`, the patch below |
| `PHYSICAL_DEVICE_VULKAN_1_2_FEATURES` | `shaderInt8`, `scalarBlockLayout` | `shaderInt8` by wgpu where present; `scalarBlockLayout` chained here |
| `PHYSICAL_DEVICE_VULKAN_1_3_FEATURES` | `shaderIntegerDotProduct` | wgpu where present |
| `PHYSICAL_DEVICE_MUTABLE_DESCRIPTOR_TYPE_FEATURES_EXT` | `mutableDescriptorType` | chained here, plus the extension |
| `PHYSICAL_DEVICE_SCALAR_BLOCK_LAYOUT_FEATURES` | `scalarBlockLayout` | chained here |
| `PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES` | `shaderInt8` | wgpu where present |

Any structure it does not recognise, and any bit left over in one it does, is
a refusal: "XeSS asks for X, which this integration does not enable". That is
deliberate. Enabling a feature the integration does not understand could
produce a device that fails later, or one that was never going to work; a
reason that XeSS is off on this Vulkan device is the better answer.

Before anything is switched on, the integration reads the GPU's own
`VkPhysicalDeviceFeatures2` through a chain of its own (scalar block layout,
`shaderInt8`, `shaderIntegerDotProduct`, and mutable descriptor type where the
extension exists) and compares. If the GPU lacks
what XeSS wants (`mutableDescriptorType`, `scalarBlockLayout`, `shaderInt8`,
`shaderIntegerDotProduct`, or any core bit), nothing is changed and the device
callback records "the GPU lacks ...". The device is created as Bevy would have
created it, and only XeSS is unavailable.

`shaderStorageImageWriteWithoutFormat` is a Vulkan 1.0 core feature, and wgpu
builds `pEnabledFeatures` from a private `PhysicalDeviceFeatures::core` that a
callback could not reach. `patches/wgpu-hal` adds `core_mut()` to it, and this
module ORs XeSS's core bits in. Without the `xess` feature the patch has no
effect.

Two features wgpu never chains (`scalarBlockLayout` and
`mutableDescriptorType`) are pushed onto `args.create_info` as leaked
`Box`es, and the extension names are leaked as `CStr`s, because wgpu keeps
both for longer than the callback can know.

### Per process, not per device

The instance and device verdicts are two `static Mutex` slots
(`INSTANCE`, `DEVICE`), not per-device state: the answer stored belongs to the
most recently created device. One process with one window and one device
(every normal run) never notices. The app tests, which build several renderers
in one process, are why the note exists.

With `DEVICE` at `Ok(())`, `xessVKCreateContext` is called with the raw
`VkInstance`, `VkPhysicalDevice` and `VkDevice` from wgpu-hal, and the rest of
the setup is the same as DirectX 12: one init, `xessGetInputResolution`, and
`xessSetVelocityScale(-w, -h)`.

### A frame

`describe()` makes a view for each texture and reads its raw handle, image,
format, width and height into `xess_vk_image_view_info`. Formats are mapped by
hand; `Rgba16Float`, `Rg16Float`, `R32Float` (the three inputs here) and a few
more the output could be. An unmapped format is an error, not a fallback.

The frame is recorded into a wgpu command buffer, with `as_hal_mut::<Vulkan>`
giving the raw `VkCommandBuffer` to `xessVKExecute`. The transitions
`prepare` recorded are the layouts the header names:
`VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL` for the inputs, `GENERAL` for the
output. Unlike DirectX 12 this is
in the frame's order, so `records()` returns true and `upscale` adds the buffer
where every other pass adds its own. The four views and the input structs are
kept until `on_submitted_work_done`, and `Drop` waits on the device before
`xessDestroyContext`, for the same reason as on DirectX 12.

## What XeSS is given

| Input | Texture | Notes |
| --- | --- | --- |
| Colour | `Rgba16Float`, render resolution | HDR scene colour, before tonemapping |
| Depth | `R32Float` | a copy of the prepass depth, reverse-Z, so `INVERTED_DEPTH` |
| Motion vectors | `Rg16Float` | Bevy's texture-space vectors |
| Jitter | `f32` pair | the sample offset in render-resolution pixels |
| Reset | `u32` | `true` on a cut, a new context, or the first frame after a skipped one |
| Exposure | none | `exposure_scale` is fixed at `1.0` |
| Responsive mask | none | null |

The three textures are copies made by `inputs.wgsl` at exactly the render
resolution, not the prepass textures themselves: the prepass depth is a
depth-aspect texture and XeSS wants a colour-aspect one, and the sizes have to
agree with what `xessGetInputResolution` chose.

### Motion vectors

Bevy's prepass writes the motion vector as `current - previous` in texture
coordinates, top-down. XeSS wants the way back to the previous frame in pixels,
so `xessSetVelocityScale` is given `(-w, -h)`: both axes negated, once, at
context creation.

That is the 2026-12-05 fix. Before it the scale negated X only, which sent
every vertical motion the wrong way and smeared the reprojection. With both
axes it matches what the shared `motion_vector_scale` helper gives FSR, DLSS
and frame generation, which is `(-render_size)` as well.

### Jitter

`upscaling.rs` computes `jitter` as `-TemporalJitter::offset`, because Bevy
jitters the projection, which moves the picture the other way. That value is
in the XeSS convention already (the sample offset, x right, y down), and is
passed through on both APIs without a flip. Negating Y (as before 2026-12-05)
made XeSS accumulate each frame half a jitter step away vertically, which
blurs and doubles edges. The jitter sequence repeats after
`ceil(8 * ratio^2)` frames: 18 at 1.5x, 32 at 2x.

## Settings and behaviour

`Upscaling { technique: Technique::Xess, .. }` selects it, and `Auto` may.
Automatic selection takes the best the machine has: DLSS, FSR 4, XeSS,
MetalFX, FSR 3.1, FSR 1, in that order. On the Iris Xe, where FSR 4 and DLSS
do not exist, `Auto` is XeSS. While an upscaler runs, TAA is removed from the
camera, since two temporal filters would fight over the same history.

- **Quality** is a code handed to the SDK; the render size is whatever
  `xessGetInputResolution` returns for it, and the main pass is overridden to
  that size. The SDK documents the scale factors as 3.0, 2.0, 1.7, 1.5 and 1.0,
  which is what `UpscalingQuality` names. The integer ratios behind them are
  used for mip bias and the jitter length, from the size XeSS returned rather
  than from the enum.
- **Sharpness** is not passed: XeSS has no sharpness setting in this API.
  `Upscaling::sharpness` is FSR's.
- **Reset**: `upscaling.reset || fresh`. `fresh` is true on the frame a context
  is built and on the first frame after one did not run (a resize, a camera
  that was not usable, a frame that returned early), so history never spans a
  resolution change.
- **Rebuilds** go through `ResizeGate`: a new output size or quality waits for
  twelve stable frames before a context is rebuilt, so dragging a window edge
  does not create one per frame. A context can be up to one quality step or one
  size behind for those frames.
- **Cameras** must be perspective, `Msaa::Off`, cover the whole target,
  `Rgba16Float` (Hdr), with `TemporalJitter`, `DepthPrepass` and
  `MotionVectorPrepass`, and at least 32 px of output. `Upscaling` requires
  `TemporalJitter`, `MipBias`, `DepthPrepass`, `MotionVectorPrepass` and `Hdr`
  itself; the rest is checked and warned about once, and the camera renders
  native.

## Failure modes

Nothing is substituted when XeSS cannot run. The selection is kept, nothing
runs, the camera renders at full resolution with TAA, and the reason is kept
for the settings panel.

| What happened | Reported |
| --- | --- |
| `libxess.dll` not found | `XeSS runtime not found: deploy libxess.dll next to the executable or set BEVY_RENDER_TARGETS_XESS_DLL (a build with bevy_upscalers' auto-install feature provisions it)`. Not "unavailable": `UpscalerStatus::xess_runtime_missing` is set and the benchmark reports it as `upscaler_failed` with `upscaler_missing_runtime` |
| -1 | `XESS_RESULT_ERROR_UNSUPPORTED_DEVICE`: this GPU cannot run XeSS (it needs Shader Model 6.4 with DP4a, or Intel XMX) |
| -2 | `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`: the installed driver is older than this runtime accepts |
| -11 | `XESS_RESULT_ERROR_CANT_LOAD_LIBRARY`: the runtime could not load one of its own libraries |
| Vulkan device without the features | `not on this Vulkan device: the GPU lacks ...`, or the instance's missing extension |
| Vulkan device not made by the hook | `the Vulkan device was not created with what XeSS needs (add FrameGenPlugin before DefaultPlugins)` |
| an execute call returns < 0 | the code and name; the upscaler is marked broken, `ViewUpscaler` is removed and the next frame renders native |

The driver case is the one that bites on the validation laptop. XeSS 3.0.2 refuses
Intel driver `31.0.101.3962` (the ASUS package Windows ranks first for this
GPU's hardware id) with `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`, and Windows
Update reinstalls it over Intel's. A driver from the 32.x branch
(`32.0.101.7095` here) is accepted. `scripts/use_latest_intel_driver.ps1
-RemoveOlder` binds Intel's and deletes the outranking OEM package; the full
account is in [`bistro.md`](bistro.md), "Known issues / current limits".

`XESS_RESULT_WARNING_OLD_DRIVER` from `xessIsOptimalDriver` is only a warning:
the context exists and runs.

## Measured

1920x1200, AO off, static camera, one session, XeSS Quality:

| GPU | API | Native | XeSS |
| --- | --- | ---: | ---: |
| Iris Xe, driver 32.0.101.7095 | Vulkan | 23.1 | **27.4** |
| Iris Xe, same driver | DX12 | n/a | 15.6 |
| RX 6850M XT | Vulkan | 76.7 | **80.0** |
| RX 6850M XT | DX12 | n/a | 78.3 |

The Iris Xe's DX12 figure is from before the CPU-side DX12 fixes of
2026-12-05. In the packaged build after them, with CACAO on, XeSS Quality on
the Iris Xe's DX12 reaches 24.2 FPS against 21.0 native without AO, and 69.9
on the RX 6850M XT's DX12 against 71.6 native.

In motion, Iris Xe on Vulkan at 1600x900, AO off, Quality, one 51.6 s tour:

| Cell | FPS | p99 ms |
| --- | ---: | ---: |
| Native, TAA | 30.0 | 49.6 |
| XeSS | 33.9 | 67.0 |
| FSR 3.1 | 29.1 | 52.4 |
| FSR 1 | 34.8 | 57.4 |

- XeSS is the fastest option on Vulkan on both GPUs, and on the Iris Xe the
  first temporal upscaler that pays for itself: 27.4 against 23.1 still,
  +13% over the tour.
- It is the Intel recommendation over FSR 1 even where the frame rates are
  level (31.1 against 31.5 FPS at Quality): FSR 1 is spatial and misses the
  thin string-light wires, which XeSS reconstructs better than native.
- Edges are clean, with no doubling in the crops; the shot-by-shot
  difference against native over the tour is 1-8/255, and the larger values
  are shots landing a frame apart on a moving camera.
- A camera cut with and without the reset differs by 1.2/255 on the Iris Xe
  and 2/255 on the RX 6850M XT: at edges only.

## Limits

- **Windows only.** `xess` is `cfg(all(windows, ...))`; Vulkan support is
  Intel's Windows runtime, not a Linux one. On Linux and macOS the panel does
  not list it.
- **Super resolution only.** Frame generation and low latency are in the SDK
  and not bound: `max_multiplier` is 1 for XeSS, so no generated frames.
- **Five of the seven quality settings.** The SDK also has Ultra Quality (104)
  and Ultra Quality Plus (105), which `UpscalingQuality` has no value for.
- **No exposure texture and no responsive mask.** `exposure_scale` is 1.0 on
  every frame, so the runtime is not told when the exposure changes.
- **Its GPU time is in no pass.** On DirectX 12 it is its own command list; on
  Vulkan its own encoder. Neither is inside a diagnostic span, so
  `gpu_total_ms` does not include it and the frame time is the only measure.
- **One context per view**, rebuilt only after twelve frames at a stable size
  and quality. History does not survive a change of either.
- **The Vulkan verdict is process-wide.** Two devices in one process share the
  slot that holds the reason; the last one created decides.
- **Formats are a fixed table on Vulkan.** A texture in a format the table
  does not name is an error. In practice the camera check has already limited
  colour to `Rgba16Float`.
- **Reverse-Z and an infinite perspective only.** The init flag is set
  unconditionally, because that is what Bevy publishes; a custom projection
  with another depth convention would need this to change.
- **No XeSS Inspector capture.** Intel's XeSS Inspector is not wired in. What was checked here is the
  tour screenshots, the benchmark's `xess_version`, and differences against
  native frames.

## Licence

XeSS is a free, closed-source SDK under Intel's own licence: the runtime
binaries ship under Intel's terms and the SDK is not redistributed. See
[`shipping.md`](shipping.md) and `THIRD_PARTY_LICENSES.md`.
