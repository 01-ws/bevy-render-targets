# FSR 3.1: upscaling and frame generation

State on 2026-12-06. Bevy 0.20.1, wgpu 30, `bevy_upscalers` 0.1.0 with the
`fsr` feature (on by default).

FSR 3.1 is the cross-vendor path in this workspace: the one temporal upscaler
and frame generator that needs no vendor runtime, no signed DLL and no
per-GPU allow list. It runs as WGSL compute through
[`sp-fidelity`](https://crates.io/crates/sp-fidelity) 0.3.3, a Rust port of
AMD's FidelityFX SDK 1.1.4, and **nothing is linked or loaded at run time**.
That is the whole reason it is here: FSR 4, XeSS and DLSS each need a vendor
binary and a device that the vendor's loader accepts, while this needs five
wgpu features and a backend that can compile compute shaders.

This note is about how that integration is built, what it costs, and what has
and has not been validated. For the choice between upscalers, see
[`upscalers.md`](upscalers.md); for the platform grid,
[`support_matrix.md`](support_matrix.md); for where the numbers in this file
come from, [`perf-baseline-2026-12-05.md`](perf-baseline-2026-12-05.md).

## What runs here

| Piece | Where | What it is |
| --- | --- | --- |
| `FsrUpscaler` | `crates/bevy_upscalers/src/fsr/upscaler.rs` | FSR 3.1 temporal upscaling for one view at one pair of resolutions |
| `FsrFrameGenerator` | `crates/bevy_upscalers/src/fsr/frame_generation.rs` | Optical flow plus frame interpolation, x2 |
| `FfxWgpuBackend` | `crates/bevy_upscalers/src/fsr/backend.rs` | `sp-fidelity`'s `FfxInterface`, implemented over wgpu |
| `Upscaling`, `FrameGeneration` | `crates/bevy_upscalers/src/upscaling.rs`, `.../frame_generation.rs` | The Bevy components, the render systems and the lifetime |
| Present thread | `crates/bevy_upscalers/src/present/` | Takes a window's surface away from Bevy and presents from its own thread |

The two lower layers only know wgpu. `fsr/mod.rs` says as much: another
renderer could drive `FsrUpscaler` and `FsrFrameGenerator` directly, and their
input structs may gain fields in any release that is not a patch.

The split from the other techniques matters for reading the code. FSR 3.1 is
not the AMD SDK path (that is `fsr4`, through `fsr-sdk` and AMD's signed DX12
runtime), it is not FSR 1 (spatial EASU/RCAS behind a small TAA), and it shares
no code with DLSS. `Technique::Auto` prefers DLSS, then FSR 4, XeSS and
MetalFX, and lands on FSR 3.1 only where none of those run: it is the fallback
of the set, and the technique a settings menu offers by name.

The version is worth stating precisely, because three numbers appear in the
docs. What is compiled here is the FidelityFX SDK **1.1.4** shader set, which
the vendor matrix lists as FSR **3.1.4**; [`upscalers.md`](upscalers.md)
recommends FSR **3.1.6** as the current release to ship against. The API and
the pass structure did not change between them, but nothing in this crate has
been diffed against 3.1.6.

## The portable path

### `sp-fidelity` and the backend

AMD ships FSR 3.1's shaders as prebuilt permutations, one blob per pass per
permutation. The port carries those blobs as WGSL source, and the backend's job
is to turn a blob into a `wgpu::ComputePipeline` and to bind the resources a
dispatch names:

1. `ffx_get_wgsl_source` yields the shader text for the pass.
2. The text is rewritten in two places before it is compiled (below).
3. `naga` parses and validates it, and the backend reflects the bindings out of
   the module to build the bind group layout, binding numbers come from
   sp-fidelity's tables (`FFX_WGSL_BINDING_OFFSET_CBV`, `_SRV`, `_UAV`,
   `_SAMPLER`), and the types, counts and constant-buffer sizes come from the
   reflection. Nothing is hand-written per pass.
4. Each job's constants are copied into a uniform buffer per binding, and a
   bind group is built for the resources of that dispatch. Two groups per
   pipeline are kept, because a pass may bind one of two resource sets and
   alternate between them from frame to frame.

Two rewrites are needed for the shaders to compile at all with naga 30:

- **SPIR-V:** passing a pointer to a struct member as a function argument
  panics in naga (wgpu issue 6875). The two `RectificationBox` calls that do it
  get a local copy that is written back. Without this the upscaler runs on
  neither Vulkan nor DX12.
- **HLSL:** two storage textures with the same HLSL type but different formats
  make naga emit a duplicated `textureDimensions` helper, which DXC rejects.
  On DX12 the sizes are replaced by `vec2<u32>(16384u)`, which is larger than
  any texture here; the guards only protect accesses outside the texture, which
  Direct3D discards or answers with zero anyway.

There is also a one-line format substitution for the upscaler: its `rg16float`
read-write storage texture is declared `rgba16float`, a format wgpu accepts for
a storage binding.

A test walks every shader blob of the three effects (upscaler, frame
interpolation, optical flow) and asserts that both rewrites apply. They are
exact string matches against this version of the port, so a `sp-fidelity`
update breaks that test rather than silently producing shaders that do not
compile.

### Required features

`fsr::required_features()` is the contract:

```rust
F::SUBGROUP
    | F::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
    | F::TEXTURE_ATOMIC
    | F::TEXTURE_FORMAT_16BIT_NORM
    | F::FLOAT32_FILTERABLE
```

| Feature | Why FSR needs it |
| --- | --- |
| `SUBGROUP` | Wave operations in the reduction passes |
| `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` | Typed storage beyond WebGPU's core formats |
| `TEXTURE_ATOMIC` | `InterlockedMin` on a texture |
| `TEXTURE_FORMAT_16BIT_NORM` | The Lanczos lookup table |
| `FLOAT32_FILTERABLE` | Linear sampling of 32-bit floats |

Bevy's default `WgpuSettings` enables every feature the adapter reports, so on
desktop this reduces to the hardware and the shader compiler. **Vulkan exposes
subgroups directly. On DX12 wgpu can only expose them through DXC, and FXC
cannot compile subgroup shaders at all**. A build without Bevy's
`statically-linked-dxc`, or without a `dxcompiler.dll` next to the executable,
reports FSR as unavailable on DX12 and renders native. That is the entire
content of the "DX12 needs static DXC" line in the support matrix: it is a
compiler-path limitation, not one of FSR or of AMD's SDK.

Detection is a set difference, not a GPU name:

```rust
let missing = fsr::required_features() - device.features();
support.fsr = missing.is_empty();
status.fsr = (!missing.is_empty()).then(|| format!("the device lacks wgpu features {missing:?}"));
```

So the reason a settings menu shows is the actual missing feature list. The
demo blocks FSR on Intel DX12 by environment variable
(`BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS=1`) after a driver hang on
2026-12-04; that gate is off by default since the mip and bindless fixes of
2026-12-05 and is not part of this crate.

### Threading

`sp-fidelity` shares its backend through `Rc<RefCell<..>>`, which would make a
Bevy component `!Send`. Each `FsrUpscaler` and `FsrFrameGenerator` therefore
owns a private backend and is wrapped in

```rust
struct Isolated<T>(T);
unsafe impl<T> Send for Isolated<T> {}
```

with a `Mutex` around it for the `Sync` a component needs. The safety argument
is in the source and is narrow: the value owns *every* clone of its `Rc`s, they
are never handed out, and the non-atomic refcounts are only touched by the
thread holding the value. The mutex is never contended in practice, one
record per view per frame.

Pipelines are compiled when the effect is created, not while frames are
recorded; a GPU test asserts exactly that over four generated and three
upscaled frames. That is what makes building an upscaler a background job
(`Building::on_thread`) rather than a hitch: tenths of a second on Vulkan,
seconds where DXC compiles FSR's shaders for the first time. Until it is built
the camera renders at full resolution.

## The upscaler

### Inputs

`FsrUpscaleInputs` is small and explicit, and the formats double as the
contract with the rest of the renderer:

| Field | Format | Meaning |
| --- | --- | --- |
| `color` | `Rgba16Float` | The frame, scene-linear, **before tonemapping** |
| `depth` | `R32Float` | Reversed-Z depth, infinite far plane |
| `motion_vectors` | `Rg16Float` | Where each pixel came from, jitter excluded |
| `output` | `Rgba16Float`, `STORAGE_BINDING` | The upscaled frame, at output resolution |
| `motion_vector_scale` | `[f32; 2]` | Bevy's texture-space vectors to render-resolution pixels |
| `jitter` | `[f32; 2]` | How far the picture moved, in render-resolution pixels |
| `sharpness` | `f32` | RCAS strength, 0 to 1; 0 skips the pass |
| `delta_ms`, `near`, `far`, `fov_y` | | The camera of this frame |
| `reset` | `bool` | Forget the history before this frame |

The context is created with four flags that describe how this workspace
renders:

```rust
FFX_FSR3UPSCALER_ENABLE_HIGH_DYNAMIC_RANGE
    | FFX_FSR3UPSCALER_ENABLE_DEPTH_INVERTED
    | FFX_FSR3UPSCALER_ENABLE_DEPTH_INFINITE
    | FFX_FSR3UPSCALER_ENABLE_AUTO_EXPOSURE
```

`pre_exposure` is 1.0 and `view_space_to_meters_factor` is 1.0: exposure is
handled by the flag, not by the caller, and the scene is in metres. Three
scratch textures of the render size belong to the upscaler and are bound every
frame, dilated depth, dilated motion vectors, reconstructed previous depth.

Bevy's prepass depth is a depth texture, not a float one, and it lives at the
main pass's size, which may be larger than the render resolution when the
camera is drawn into a corner. `inputs.wgsl` therefore copies rather than
binds: a compute pass reads the depth as `texture_2d<f32>` (depth-only aspect),
the motion vectors, and the corner of the colour target, and writes three
textures of exactly the render resolution. It also sanitises what it copies into
the colour texture:

```wgsl
// NaN and infinity spread through temporal history and never leave it.
let finite = select(texel, vec4<f32>(0.0), texel != texel);
textureStore(color_out, id.xy, clamp(finite, vec4<f32>(0.0), vec4<f32>(65000.0)));
```

Colour is sanitised and clamped to 65000 so that a single bad pixel from a
shader cannot burn a permanent hole in the history.

### Resolution, jitter and the main pass

`UpscalingQuality` divides the output per axis, and the render size follows from
it (`UpscalingQuality::render_size`, rounded down per axis and at least one
texel):

| Quality | Ratio | 1920x1080 renders at |
| --- | ---: | --- |
| `NativeAa` | 1.0 | 1920x1080 (anti-aliasing only, FSR's "native AA") |
| `Quality` | 1.5 | 1280x720 |
| `Balanced` | 1.7 | 1129x635 |
| `Performance` | 2.0 | 960x540 |
| `UltraPerformance` | 3.0 | 640x360 |

The jitter comes from FSR, not from a constant: `jitter_phase_count()` asks
`ffx_fsr3_upscaler_get_jitter_phase_count` for the number of frames its
sequence takes to repeat at this pair of resolutions, and the crate walks a
Halton(2,3) sequence over that many phases, centred on zero
(`halton(i, 2) - 0.5`, `halton(i, 3) - 0.5`), so one phase of the sequence
covers exactly one pixel. **The sign is flipped at the call site**, Bevy
jitters the projection matrix, which moves the picture the other way:

```rust
// Bevy jitters the projection, which moves the picture the other way.
let jitter = (-jitter.offset).to_array();
```

`MipBias` is set to `log2(render.x / output.x) - 1.0`, so that a texture
sampled at LOD 0 in a shader still lands on the right mip at the lower render
resolution, with one level of slack for the upscaler's own sampling.

The world is drawn into the corner of the camera's textures, which Bevy
expresses with `MainPassResolutionOverride`. Bevy 0.20 heeds that in the
viewport of a pass and hardly anywhere else: shaders go by `View::viewport`,
which stays the full size, as do light clusters, ambient occlusion and the
transmissive pass. `src/main_pass.rs` exists entirely to paper over that: for
the views this crate upscales, it shrinks `View::viewport` and the
`ExtractedCamera` to the corner for the duration of the world draw, and makes
them whole again at the start of `FrameGenSystems::Upscale`. Anything else
looking at the camera before that set sees the render resolution, which is what
AO and transmission should see.

### Lifecycle and failure

Three rules keep a changing resolution from thrashing the GPU:

- **`ResizeGate`** waits for twelve stable frames after a size change before
  rebuilding, so dragging a window edge does not compile a dozen pipelines a
  frame. The first build is immediate.
- **An upscaler that fails is not replaced.** The camera goes back to full
  resolution, `ViewUpscaler::broken` is set, the reason goes into
  `last_upscaler_error()` and `UpscalerStatus`, and the same build is not tried
  again. A GPU test drives this deliberately: it hands FSR a colour texture it
  cannot read as a storage input and asserts the picture returns to the native
  reference within a frame or two.
- **A lost device is not a panic.** Every creation goes through `create()`,
  which pushes validation, out-of-memory and internal error scopes, calls the
  constructor, and reports the first error that came of it. Dispatch errors are
  collected separately (`take_job_error`), because dispatching does not report
  them. There is a test that destroys the device mid-life and expects no panic.

`reset` is one-shot: the component's flag is cleared during extraction, and
the render side additionally resets whenever the upscaler did not run for the
previous frame (`fresh`), after a build, after a fallback, after a resize.

## Frame generation

Frame generation runs through the same WGSL path, at x2, with a separate
present thread. `FrameGenSupport::max_multiplier` returns 2 for
`ActiveTechnique::Fsr`: the port ships x2 only.

### The three stages

One rendered frame goes through three port-level calls into one encoder:

1. **Prepare**: dilate depth and motion vectors and reconstruct the previous
   frame's nearest depth, at render resolution.
2. **Optical flow**: estimate the motion between this frame and the last from
   the presented pixels. Two textures belong to the generator: `fsr_optical_flow`
   at output/8 in `Rg16Sint`, and `fsr_scene_change`, a 3x1 `R32Uint` that
   catches cuts the caller did not report.
3. **Interpolate**: synthesise the frame half way between the last one and
   this one, at output resolution.

The inputs differ from the upscaler's in a way that matters:

| Field | Format | Note |
| --- | --- | --- |
| `color` | `Rgba8Unorm`, output resolution | The frame **as it is going to be presented**, display-encoded sRGB |
| `hudless` | `Rgba8Unorm`, output resolution | The same frame without the user interface |
| `depth`, `motion_vectors` | `R32Float`, `Rg16Float` | Render resolution, as for the upscaler |
| `output` | `Rgba8Unorm`, `STORAGE_BINDING` | The generated frame |
| `camera_position`, `camera_axes` | world space | Up, right, forward; for disocclusion |
| `frame_id` | `u64` | Counts up by one every frame, also while nothing is generated |

Frame generation works on **presented** pixels, not scene-linear ones, so it
runs after tonemapping and after everything that shapes the final image. That
is also why `protect_ui` exists: if the user interface is drawn into the colour
the generator sees, it moves with the picture behind it and smears. With a
hudless frame the generator keeps the interface still and interpolates only
what is under it. The two are compared by the optical-flow pass; when the
hudless texture is missing, the colour is used for both, and the flag is fixed
at build time, a generator built with `hudless: true` refuses a frame without
one rather than comparing one kind of picture with the other:

```rust
if inputs.hudless.is_some() != self.hudless {
    return Err(FrameGenError::Fsr { what: "generating a frame", .. });
}
```

The `hudless` capture is a blit of the finished picture, made with the same
`BlitPipelineKey` Bevy uses to copy the window, so that where there is no user
interface both are identical to the last bit.

`compile_late_pipelines` is the one piece of the generator that looks odd. The
port compiles the interpolation's prepare pipelines on the **first** prepare,
which is too late: by then the frame is being recorded, and a pipeline
compilation inside a recorded frame stalls it. So the generator creates a
throwaway 64x64 interpolation context, runs one prepare into a command list it
then drops, tells the backend to keep the pipelines across the context's
destruction, and destroys it. Nothing of that prepare reaches the GPU.

### Reset and the frame that is not generated

`reset` covers camera cuts, a changed camera, and the first frame after a
build. A reset frame's `output` is defined to be a copy of the frame, and the
Bevy side does not count it as generated:

```rust
let reset = generation.reset || !warm || previous.is_none();
...
if reset {
    // There is nothing between two frames that have nothing to do with each other.
    return 0;
}
```

`warm` is cleared whenever an early return leaves a gap in the generator's
history (a resize, a minimised window, a missing hudless frame), so a gap of
any length costs one reset, not a smear across it. `previous` is discarded when
a different camera renders into the same window.

Generation is skipped, without an error, when: the camera is not `Msaa::Off`
(warned once), the view has a viewport of its own or the window was just
resized, the view inputs are not filled, `protect_ui` is on and no hudless frame
was captured, or the output is under 64 pixels on a side. Each of those would
otherwise present a frame computed from the wrong coordinates.

### The present thread

A rendered frame and the frame generated before it become ready at the same
instant, but belong on screen half a frame apart. Sleeping on the render thread
to space them would hold up the next frame, so the window's surface moves to a
thread of its own (`src/present/`), which may sleep as long as it has to.

The takeover uses only public Bevy API, which is worth spelling out because it
is the part most likely to break on a Bevy update. Bevy creates a surface for
every window with a `RawHandleWrapper` in the render world and renders to
whatever texture view an `ExtractedWindow` names. So the crate:

1. Takes the `RawHandleWrapper` and the `ExtractedWindow` off the window entity
   before Bevy creates surfaces, drops Bevy's `SurfaceData`, waits for the
   device to idle, and creates its own surface from the raw handle, on the
   main thread on Apple platforms, where a window may only be touched there.
2. Names its own frame texture as `swap_chain_texture_view`, with
   `Rgba8Unorm` as the texture format and `Rgba8UnormSrgb` as the view format,
   so Bevy renders into it exactly as it would into the swapchain.
3. Configures the surface with one more frame of latency
   (`desired_maximum_frame_latency + 1`), because with generated frames there
   are more frames in flight.
4. Presents from the thread, copying each frame with a full-screen blit through
   an sRGB view so the values come out as they went in.

Slots bound how far the renderer runs ahead: two for a plain window, three when
more than one frame is generated per rendered one, since the first is on its
way to the screen for most of a frame. The rendered frame's slot is handed back
as soon as *its* copy is submitted, not when it is presented, so the next frame
can start.

Pacing is what makes the extra frames worth anything. `Pacer` keeps the last
ten intervals between sets of frames, needs four before it spaces anything
(and never spaces a single frame), takes an interval over 2.5x the mean or over
0.5 s as a hitch and starts over, and presents at

```text
mean / frames - 0.1 * deviation - 0.2 ms
```

The last frame of a set therefore goes out just before the next set is
expected. Two details in `thread.rs` are there because of measurement:

- **Copies are submitted as soon as a surface texture is available, and only
  the presentation is delayed.** There is one queue in wgpu; a copy submitted
  after the next frame's work waits for all of it. That was the 13.2 ms stall
  per frame on AMD DX12.
- **The thread lets go of the window handle at the same moment Bevy does.**
  Dropping the last handle drops the window, and on macOS that waits for the
  main thread, which at exit may be waiting for the render thread.

Giving the window back is symmetric and total: `release` clears the swapchain
fields, drops the presenter and its thread and returns the handle;
`TakeoverFailed` stops a window being retried every frame; a surface lost again
within two seconds of the presenter getting one abandons the window rather than
looping. A dead thread is noticed through a disconnected slot channel and Bevy
presents again.

## The patches FSR needs

FSR 3.1 upscaling alone needs none of the local patches: it records some ten
passes. Frame generation records about **145 passes, roughly 300 command lists,
into one encoder per frame**, and that is what exposed the two command-pool bugs
in wgpu-hal 30.0.2. Two smaller patches matter to the present thread as well:

| Patch | Symptom | Cause | Fix |
| --- | --- | --- | --- |
| DX12 command allocators and lists | `DXGI_ERROR_DEVICE_RESET` on AMD within 6–10 s; D3D12 debug layer "Kernel memory failure", ~20,000 live lists at exit | Each pooled encoder kept every closed list and its allocator; every pooled allocator grew to the size of the frame-generation recording | Closed lists go to one pool per device (at most 1,024 idle); recordings past 64 lists continue on one of a few shared big allocators |
| Vulkan command pools | "Out of memory" on Intel's Vulkan driver within 5–10 s; AMD unaffected | Same shape: each pooled encoder kept every command buffer it allocated, and its pool is reset without `RELEASE_RESOURCES` | Recordings past 64 command buffers continue on a shared `BigCommandPool` lent by the device |
| Vulkan swapchain after a device loss | Panic in `release_resources` ("Trying to destroy a SwapchainAcquireSemaphore that is still in use") | wgpu-core keeps a texture acquired before the loss | A semaphore a surface texture still holds is left alone, with a warning |
| `bevy_render` screenshots | F12 and the bench's screenshot skipped the window ("Unknown window for screenshot") | Bevy found the window by its `SurfaceData`, which the takeover removed | `prepare_screenshots` falls back to the window's own size and `swap_chain_texture_view_format` |

Both allocator fixes went through a first version that *recreated* the big
allocator on every reset instead of reusing it. It fixed AMD and cost Intel's
DX12 driver about 40% with frame generation on (6.1/6.6 against 10.4/10.5 FPS);
on Vulkan it fixed Intel and cost the RX 6850M XT a quarter of its frame rate
(43.0–44.7 against 59.7 FPS). Reuse is the whole point: no allocation happens
per frame. Details and the raw before/after tables are in
[`../patches/README.md`](../patches/README.md).

Without the command-pool patches, AMD's DX12 driver and Intel's Vulkan driver
run out of memory and lose the device within seconds, the support matrix's
note is exact, and the two GPUs in this workspace are precisely the two that
fail.

## Validation status

What [`support_matrix.md`](support_matrix.md) records, and no more:

| Platform | FSR 3.1 upscaling | FSR 3.1 frame generation |
| --- | --- | --- |
| Windows Vulkan | Validated | Validated 2026-12-05 (RX 6850M XT, Iris Xe) |
| Windows DX12 | Validated with static DXC, on AMD and NVIDIA, and on Intel driver 32.0.101.7095 | Validated 2026-12-05, same hardware, with DXC |
| Linux Vulkan | *Expected*: implemented, not run | *Expected*: implemented, not run |
| macOS Metal | Validated 2026-12-05 (A18 Pro) | Validated 2026-12-05 (A18 Pro); 6.5 FPS rendered |
| WebGPU | Unvalidated | Unvalidated |

Linux and Vulkan frame generation beyond that row has not been measured here.
The upstream crate's own automated tests run FSR against scenes with known
answers on software Vulkan in CI, and by hand on a Radeon RX 7900 XT on Vulkan
and DX12 through vkd3d-proton, where generated frames come within 44–55 dB of
the truth; that is the port's evidence, not this workspace's.

The Intel DX12 history is worth keeping, because it is easy to read the gate as
a property of FSR. On 2026-12-04 driver 32.0.101.7095 hung the GPU (`igfxn`,
event 4101) about 11 s into CACAO + FSR 3.1 on DX12, with 200+ ms frames
because texture mips were missing and DX12 bindless was off. After both fixes
the same driver ran FSR 3.1 alone, CACAO alone, and both together for minutes
with no reset.

## What it costs

### Upscaling

FSR 3.1 Quality, AO off, 1920x1200, Bistro, FPS (native in the same row):

| GPU | Backend | Native | FSR 3.1 Quality |
| --- | --- | ---: | ---: |
| Iris Xe | Vulkan | 22.3 | 21.5 |
| Iris Xe | DX12 | 16.4 | 16.5 |
| RTX 3050 Ti | Vulkan | 47.8 | 50.4 |
| RTX 3050 Ti | DX12 | 40.0 | 43.1 |
| RX 6850M XT | Vulkan | 74.6 | 75.9 |
| RX 6850M XT | DX12 | 70.1 | 73.1 |
| Apple A18 Pro | Metal (2816x1762) | 21.2 | 13.5 |

Its own GPU time is 1.4 ms on the RX 6850M XT and 12.5 ms on the Iris Xe at
1920x1200 (Vulkan, first matrix); the Iris Xe is the case where the pass costs
about what the lower render resolution saves, which is why it breaks even there
and wins on the two discrete GPUs. On the A18 Pro the WGSL passes cost more
than the resolution saves, and MetalFX is the Mac upscaler instead.

In motion the picture is clean: over the Iris Xe tour there was no ghosting
against native (mean difference 1–8/255, the larger values at shots that
landed a frame early or late), and resetting the history on a cut differs from
not resetting by 1.7/255, the same order as the RX 6850M XT's 2/255.

### Frame generation

Current state after the pacing fix (`dist` build, 1920x1200, AO off, FSR 3.1
Quality, x2, v-sync on a 120 Hz panel). "Rendered" is the rate the renderer
runs at, presented is twice that, and "alternation" is the share of consecutive
frame times that differ by more than 40% of the median, 0.00 means even
spacing, which is the whole point of the pacer:

| GPU | Backend | Cell | Rendered FPS before | Rendered FPS now | p99 ms | Alternation |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| RX 6850M XT | DX12 | still, 60 s | 40.9 | 60.0 | 17.5 | 0.00 |
| RX 6850M XT | DX12 | tour | 45.9 | 60.0 | 17.5 | 0.00 |
| RX 6850M XT | Vulkan | still | 55.5 | 60.0 | 17.4 | 0.00 |
| Iris Xe | DX12 | still, 60 s | 11.2 | 11.2 | 94.4 | 0.00 |
| Iris Xe | Vulkan | still, 60 s | device lost | 13.4 | 101.4 | 0.06 |

Without frame generation, the same runs: RX 6850M XT DX12 77.5, Vulkan 78.0,
Iris Xe DX12 17.0 FPS. So on the RX 6850M XT the panel gets 120 frames a
second for 60 rendered ones; on the Iris Xe, frame generation costs about a
third of the rendered rate and the presented rate is still under the refresh,
which is why it does not pay there. Every cell had a generated frame for every
rendered one (3,047 for 3,047 in the `protect_ui` run; 4,911 for 4,911 over
120 s on AMD DX12). The A18 Pro renders 6.47 FPS with it against 13.2 without.

Two rules from the component's own documentation, both consequences of that
table: frame generation makes motion smoother, not input faster, because a
rendered frame is held back by half a frame so the generated one can go first;
and it pays off from about 50 rendered frames a second, below which the picture
between two frames is guessed over too long a way. Cap the frame rate by
rendered frames, not presented ones, `FrameGenerationStats` counts both.

## Known limits

Mostly from the crate's "Limitations" section, plus what this integration fixes
in place:

- Perspective cameras with `Msaa::Off` that cover their whole target; one
  frame-generating camera per window.
- No NVIDIA Reflex. On Vulkan it would be `VK_NV_low_latency2`, which wgpu 30
  cannot chain to swapchains and submissions.
- Generated frames are presented by this crate, not by the driver: no hardware
  flip metering (`VK_NV_present_metering` needs the same wgpu support), and a
  GPU busy with the next rendered frame delays the one that is due, because
  there is one queue.
- After upscaling, the prepass depth and motion vectors stay at the render
  resolution. Bevy's `MotionBlur` and `DepthOfField` read the wrong pixels on
  an upscaled camera (as with Bevy's own DLSS) unless the quality is `NativeAa`.
- SDR output. Bevy's window screenshot path looks the window up by the surface
  it no longer owns; the `bevy_render` patch restores it, and rendering to an
  image avoids the question.
- With several windows, resize only those Bevy presents while no other window
  generates frames, and close rather than despawn them.
- The optical flow and the interpolation run with a fixed luminance range of
  0 to 200 and the sRGB transfer function. Both are constants in
  `fsr/frame_generation.rs`, not settings, so a scene mapped far outside that
  range would want them changed.
- The two constants that describe the camera's depth convention are fixed:
  `FFX_FSR3UPSCALER_ENABLE_DEPTH_INVERTED | ..._DEPTH_INFINITE`. Bevy's
  perspective projection is infinite reverse-Z even when `far` is finite (`far`
  is a culling distance), so this is right for `Camera3d` and wrong for a
  custom projection.

## Using it

The `fsr` feature is on by default, so FSR 3.1 is the one technique with
nothing to fetch:

```toml
[dependencies]
bevy_upscalers = { path = "crates/bevy_upscalers" }
```

```rust
use bevy::prelude::*;
use bevy_upscalers::prelude::*;

fn setup(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Msaa::Off,
        DepthPrepass,
        MotionVectorPrepass,
        Upscaling {
            technique: Technique::Fsr,
            quality: UpscalingQuality::Quality,
            ..default()
        },
        FrameGeneration { protect_ui: true, ..default() },
    ));
}
```

`Upscaling` brings `TemporalJitter`, `MipBias`, `DepthPrepass`,
`MotionVectorPrepass` and `Hdr` with it. Leave other temporal anti-aliasing off
the camera: the crate does not stack them, and the demo removes
`TemporalAntiAliasing` while an upscaler runs and puts it back when the upscaler
is off. In the Bistro demo, `U` cycles the upscaler and the live settings panel
shows the result; `FrameGenerationDebug::OnlyGenerated` presents nothing but
generated frames, which is how the UI smearing was demonstrated, and `Internals`
shows FSR's own debug view of the interpolation.

To see what is running: `FrameGenSupport` for availability, `UpscalerStatus`
for the vendor's or the device's reason, `FrameGenerationStats` for the
rendered and generated counts, and the log line at startup
(`FSR available / ...`) for the summary. Nothing is ever substituted silently:
a technique that cannot run keeps its selection, renders native, and reports
the reason.

Ordering with ambient occlusion is in [`upscalers.md`](upscalers.md): render AO
at render resolution, apply it to the ambient path before the upscaler, and let
FSR reconstruct at output resolution. With Solari the same pairing is measured
in [`solari-denoising.md`](solari-denoising.md): SVGF with FSR 3.1 Quality is
38.5 FPS against 10.1 FPS for Solari with ReSTIR and no upscaler on the RX
6850M XT (the settings differ in more than the denoiser, that document has the
like-for-like rows).

## See also

- [`upscalers.md`](upscalers.md): which upscaler to use, and the vendor SDK paths
- [`support_matrix.md`](support_matrix.md): the platform grid and the Intel DX12 gate
- [`perf-baseline-2026-12-05.md`](perf-baseline-2026-12-05.md): every number quoted here, with its raw data path
- [`../patches/README.md`](../patches/README.md): the wgpu-hal and bevy_render patches frame generation needs
- [`cortao.md`](cortao.md): the AO that runs before this, at render resolution
