# FSR 4

AMD FSR Upscaling 4 is the only upscaler in this workspace that runs AMD's own
code rather than a port of it. It is implemented on DirectX 12 in
`crates/bevy_upscalers` (`src/fsr4.rs`, enabled by the `fsr4` feature, compiled
on Windows only), through AMD's signed runtime from FSR SDK 2.4 and the
`fsr-sdk` crate. It is validated on the RX 6850M XT. There is no Vulkan path
yet.

The integration is strict. AMD's loader picks a provider for the device it is
given, and on a GPU that cannot run FSR 4 it picks FSR 3.1.6 without saying so.
Running that under the FSR 4 name would be a different upscaler with a
different picture and cost, so this integration asks the runtime which provider
it selected and reports FSR 4 as unavailable, with the provider named, when it
is not 4.x. Nothing stands in.

## What runs

| Item | Value |
| --- | --- |
| Upscaler | AMD FSR Upscaling 4.1.2 |
| Runtime | FSR SDK 2.4 signed binaries: `amd_fidelityfx_upscaler_dx12.dll` and `amd_fidelityfx_loader_dx12.dll` |
| Binding | `fsr-sdk` 0.3 (`dx12`, `movable`) |
| Backend | DirectX 12, Windows only |
| Frame generation | none; FSR 4's is not wired |
| Source | closed; free to ship under AMD's FSR SDK licence |

Enable it with `features = ["fsr4"]` on `bevy_upscalers`, or `--features fsr4`
for the demo; the demo's `full` feature includes it.

The DLLs are not in the repository. On Windows x64 a build with
`auto-install` (which `bevy_render_targets`' `fsr4` feature, and so the
demo's default build, turns on) downloads and caches them, see "Finding the
runtime". `scripts/fetch_vendor_sdks.ps1` can still put the SDK under
`vendor/`, and `scripts/stage_vendor_runtimes.ps1` copy the two DLLs into
`target/debug` and `target/release`. A packaged build takes them from
`--ffx-sdk` or `FFX_SDK`, `vendor/` or the provisioned cache
(`docs/shipping.md`).

Two versions are worth keeping apart. `fsr-sdk` 0.3 documents the ABI it was
written against as SDK v2.3.0, and this tree stages the 2.4.0 binaries. That
pair works (the provider reports 4.1.2), but it is a pair: change one and the
other is part of the test.

## Where it sits in the frame

```text
render at the render resolution, with the camera sized to it
    -> prepass: depth, motion vectors
    -> main pass
    -> copy_inputs: colour, depth, motion vectors into RGBA16F / R32Float / Rg16Float
    -> FSR 4: wgpu transitions, then its own DirectX 12 command list
    -> Bevy's post-processing, now at output resolution
    -> UI
```

`upscale` runs first in `FrameGenSystems::Upscale`
(`Core3dSystems::EarlyPostProcess`). It records the resource transitions with
wgpu, stores the frame's inputs on the view, and returns. `upscale_deferred`
runs straight after it, after `ApplyDeferred`: it flushes wgpu's command
buffers, so everything recorded for the view so far is submitted, then records
FSR 4 and executes it. From `FrameGenSystems::Upscale` on, the picture is at
output resolution, as with the other temporal techniques.

## Finding the runtime

`find_dll` (`crates/bevy_upscalers/src/runtime_dll.rs`) looks for
`amd_fidelityfx_upscaler_dx12.dll` in this order:

1. `BEVY_RENDER_TARGETS_FSR4_DLL`, if it names an existing file; The older name `CORTAO_FSR4_DLL` still works, with a deprecation warning.
2. the executable's own directory;
3. the current directory;
4. `$CARGO_MANIFEST_DIR/target/runtime`, which is what `cargo run` finds after
   the staging script has run;
5. with `auto-install`, the copy the build provisioned:
   `<target>/vendor-runtimes/FidelityFX-SDK-2.4.0/`, looked for in the folders above the
   executable (up to six, enough for cargo's test programs), and taken only when both DLLs there
   have their pinned SHA-256; they are then kept open, unwritable, for the
   life of the process. The loader is loaded first, by its full path, so that
   the upscaler finds it by name as it would next to the executable.

The loader DLL is shipped beside it, and the staging script and `cargo xtask
dist` copy both; steps 1 to 4 only look for the upscaler DLL. When no step
finds a file, the reason is reported at startup and the camera renders
native:

```text
FSR 4 runtime not found: deploy amd_fidelityfx_upscaler_dx12.dll next to the executable or set BEVY_RENDER_TARGETS_FSR4_DLL (a build with bevy_upscalers' auto-install feature provisions it)
```

That is not reported like a GPU that cannot run FSR 4:
`UpscalerStatus::fsr4_runtime_missing` is set, and the benchmark writes the
reason as `upscaler_failed` with `upscaler_missing_runtime: true` instead of
`upscaler_unavailable`, so a test matrix on a machine without the runtime
fails instead of passing without FSR 4.

### Provisioned at build time

The `fsr4` feature of `bevy_render_targets` (and so of `bistro_demo`, where it
is on by default) turns on `bevy_upscalers/auto-install`. On Windows x64 the
build script of `bevy_upscalers` then downloads the FSR SDK 2.4.0 tag archive
from AMD's GitHub repository (about 250 MB), takes only the two DLLs out of
`Kits/FidelityFX/signedbin`, checks each against its pinned SHA-256 (GitHub
builds tag archives on request, so the archive itself has no fixed hash), and
caches them in `<target>/vendor-runtimes/FidelityFX-SDK-2.4.0/`; the archive
is deleted. Later builds find the files there and download nothing; `cargo
clean` removes them, and a deleted file comes back with the next build. The
pins are in `crates/bevy_upscalers/src/runtime_pins.rs`, the same as in
`scripts/fetch_vendor_sdks.ps1`. By building with the feature you accept
AMD's licence for the files.

No path of the build machine is compiled into the game: the cache is found
from where the executable is. A game moved out of the target directory needs
the DLLs next to it, which is what `cargo xtask dist` does (it takes them
from the cache too).

Without the network, put `FidelityFX-SDK-v2.4.0.zip` in that folder by hand
and build again, or set `BEVY_UPSCALERS_NO_RUNTIME_DOWNLOAD` to build without
provisioning (the game then reports the runtime missing unless it is deployed
some other way).

Nothing else about FSR 4 is configurable through `FrameGenSettings`: there is
no settings struct, no path list and no project identifier, unlike DLSS.

## Provider selection

The order of calls is the whole story:

1. `MovableRuntime::load(&dll)` loads the signed upscaler DLL and resolves its
   exports.
2. `runtime.upscaler_dx12(raw_device)` binds the `ID3D12Device` that wgpu
   created, with the default provider request, that is, AMD chooses.
3. `create(&options)` builds the context for the chosen provider.
4. `upscaler.provider()` returns the selected provider's name, which for this
   runtime is its version string.

At startup `available()` does exactly this with a throwaway context, 32x32
upscaled to 64x64, reads the name, and drops the context. That probe is also
the only proof that the DLL loads and that a context can be created at all; a
broken runtime fails here rather than on the player's first frame.

A name that starts with `4` (after trimming) is FSR 4. Anything else is
reported as unavailable, with the provider in the message and in
`UpscalerStatus::fsr4_provider`:

```text
AMD's runtime only offers FSR 3.1.6 on this GPU (FSR 4 needs an AMD RDNA GPU); not running it as FSR 4
```

Outcomes:

| Device | Provider | Result |
| --- | --- | --- |
| AMD RX 6850M XT, DX12 (RDNA 2) | 4.1.2 | available; the panel shows "FSR 4 version 4.1.2" |
| Intel Iris Xe, DX12 | 3.1.6 | unavailable, provider named |
| NVIDIA RTX 3050 Ti, DX12 | 3.1.6 | unavailable, provider named |
| any Vulkan device, runtime present | n/a | "FSR 4 needs a DirectX 12 device" |

The last row is not a provider decision: `device.as_hal::<Dx12>()` returns
`None` on Vulkan and the constructor stops there, after the DLL lookup.

Two descriptions elsewhere are looser than the code. The comment at the top of
`fsr4.rs` says the loader selects FSR 4 on RDNA 3/4, and `docs/targets.md` says
FSR 4 "runs through its FSR 3.1.6 fallback on RDNA 2". The validated part is
RDNA 2 and it reports 4.1.2, so neither a comment nor a generation table
decides: the provider does. AMD's published support list is RX 6000/7000/9000 and select Ryzen AI / Z2
parts.

## What it is given

| Input | In Bevy | FSR 4 receives |
| --- | --- | --- |
| Colour | `RGBA16F`, scene-linear, before tonemapping, render size | as is |
| Depth | `R32Float`, reversed-Z, infinite far plane | `DepthConvention::ReversedInfinite`, `CameraParameters::new_infinite(near, fov_y, 1.0)` |
| Motion vectors | `Rg16Float`, previous to current, in UV | multiplied by `(-render_width, -render_height)`: current to previous, in pixels |
| Jitter | `TemporalJitter`, in render pixels | negated: Bevy jitters the projection, which moves the picture the other way |
| Frame time | real delta, clamped to 0.1–100 ms | `FrameTimeMillis` |
| Exposure | Bevy's HDR path | `ExposureMode::Automatic` and `ExposureInput::Automatic`; no 1x1 exposure texture |
| History | `Upscaling::reset`, or a frame the upscaler did not run | `HistoryAction::Reset` |

The depth convention is fixed to infinite on this path. `CameraFrame` exists
only for perspective cameras, and Bevy's perspective projection is infinite
reverse-Z even when `far` is finite (`far` is a culling distance, not a depth
clip), so `prepare_upscalers` builds every upscaler with `depth_infinite: true`
and the constructor keeps the flag for other renderers. The finite branch in
`evaluate` (`CameraParameters::new(near, far, fov_y, aspect)`) is therefore not
exercised here; `aspect` comes from the output size.

Exposure is automatic because Bevy owns exposure in the HDR camera path. FSR 4
derives a value from the colour signal and the frame time, which avoids
plumbing a 1x1 exposure texture through the render graph for a value the
upscaler can estimate itself.

Motion vectors need the sign and the scale explained. Bevy's prepass writes
where each pixel came from, in texture coordinates; FSR wants the way back to
the previous frame, in pixels. Multiplying by the negative render size does
both in one step, which is exactly what `MotionVectorScale::Native` means: a
literal multiplier applied to the UV displacement.

Jitter is a Halton (2, 3) sequence offset by −0.5, wrapped over
`jitter_phase_count`. That count is computed as
`ceil(8 * (output_width / render_width)^2)`, the formula AMD's FSR 3.1 query
uses, with one difference: that query truncates and this rounds up, so at
Balanced (1.7×) it is 24 rather than 23. Either is a valid sequence length and
the count is not reported to the runtime; it only sets how long the jitter
takes to repeat. The binding also exposes the selected provider's own
`jitter_phase_count`, which this path does not call.

## Settings

FSR 4 is selected with the `Upscaling` component:

```rust
Upscaling {
    technique: Technique::Fsr4,
    quality: UpscalingQuality::Quality,
    reset: false,
    ..default()
}
```

`Technique::Auto` prefers DLSS where it runs, then FSR 4, then XeSS, then
MetalFX, then FSR 3.1, then FSR 1. On an AMD machine whose runtime offers 4.x,
`Auto` is FSR 4.

Quality sets the render size per axis, rounded down:

| Quality | Ratio | Render size for 1920x1200 |
| --- | ---: | --- |
| `NativeAa` | 1.0 | 1920x1200 |
| `Quality` | 1.5 | 1280x800 |
| `Balanced` | 1.7 | 1129x705 |
| `Performance` | 2.0 | 960x600 |
| `UltraPerformance` | 3.0 | 640x400 |

`sharpness` has no effect on FSR 4. It is FSR 3.1's and FSR 1's field; FSR 4's
frame parameters leave sharpening disabled, and the FSR 4 input struct has no
sharpness field to set. Use Bevy's `ContrastAdaptiveSharpening` after
upscaling if a picture needs it.

The camera requirements are the same as the other temporal techniques, and
they are checked every frame: `Msaa::Off`, a viewport that covers the whole
target, `Hdr` (the target must be `RGBA16Float`), `TemporalJitter`,
`DepthPrepass` and `MotionVectorPrepass`. `Upscaling` brings `Hdr`, the
jitter, the mip bias and both prepasses itself. A view that lacks one is not
upscaled at all: it renders at full resolution, with a one-time warning for
the MSAA, viewport, format and jitter cases. There is no error to handle and no
partial mode: the picture is simply native that frame.

`reset` forgets the history for one frame and clears itself. The upscaler also
resets whenever it did not run for the previous frame, through its `fresh`
flag, so a resize, a missing prepass or a failed frame does not leave history
from before it.

A context is created for one pair of sizes and one depth convention, so a
change of technique, quality or output size builds a new one. The first build
is immediate; later ones wait for twelve frames of a stable size
(`ResizeGate`), which keeps a dragged window edge from rebuilding every frame.
Until the new context exists the camera renders at full resolution. Unlike FSR
3.1, whose pipelines compile on a worker thread, FSR 4 is built on the render
thread (`Building::Done`), inside `prepare_upscalers`; the frame that starts the
build is the frame that pays for it.

Frame generation is not part of this path. `FrameGenSupport::max_multiplier`
returns 1 for FSR 4, and the crate's frame-generation selection only considers
DLSS and FSR 3.1. `bevy_render_targets` removes `FrameGeneration` outright
when the upscaler is FSR 4, so the demo never asks. A hand-built
`FrameGeneration` left on `Auto` beside an FSR 4 upscaler would resolve to FSR
3.1 frame generation if FSR 3.1 is available; an explicit `Technique::Fsr4`
generates nothing.

## Reporting

Two resources carry the state, in four fields, all filled when the renderer
comes up:

| Where | What |
| --- | --- |
| `FrameGenSupport::fsr4` | whether FSR 4 can run, for menus |
| `UpscalerStatus::fsr4` | the reason it cannot, or `None` |
| `UpscalerStatus::fsr4_provider` | the provider AMD selected, e.g. `4.1.2`, also when FSR 4 is refused |
| `UpscalerStatus::fsr4_runtime_missing` | the reason is that the runtime is not deployed (an installation error, not the GPU) |

The demo turns that into the line under the anti-aliasing row: "FSR 4 version
4.1.2" in the normal colour, or "FSR 4: not available. <reason>" in the warning
colour. A failed frame is separate from an unavailable technique: it goes to
`last_upscaler_error()` and `UpscalerReasons::failure`, the view drops its
upscaler, and the next frame renders native.

Applications can also lock the technique: `RenderTargetPolicy::lock(UpscalerTechnique::Fsr4)`
or `BEVY_RENDER_TARGETS_LOCK=fsr4` turns it off whatever the machine can do,
with `disabled by the application` as the reason. The Intel DX12 gate, when it
is switched on, blocks FSR 4 with the other DX12 upscalers.

## Command lists and synchronisation

wgpu does not hand out its DirectX 12 command lists, and a native upscaler
records into one of its own. `native.rs` keeps a small pool of direct lists and
allocators, and one fence, on wgpu's device and queue:

1. `prepare` records the transitions on a wgpu encoder (colour, depth and
   motion vectors to `RESOURCE`, the output to `STORAGE_READ_WRITE`), and that
   buffer is submitted with the rest of the frame.
2. `upscale_deferred` flushes wgpu's buffers, so the transitions and everything
   drawn before them are in flight.
3. The frame is recorded through `upscaler.record(list, &resources, &frame)`
   into a list from the pool, the list is closed, executed on wgpu's queue, and
   the fence is signalled.
4. The textures the recording used are held in the list's `kept` vector, and
   the allocator is reused only when the fence's completed value says the GPU
   is done with it.

There is no CPU wait anywhere in this path: unlike the XeSS and DLSS paths,
FSR 4 never calls `CommandLists::wait`. If recording fails, the list is closed
whatever happened, because a list that is not closed cannot be reset again;
the error is reported, the upscaler is marked broken, and the next frame
renders full resolution.

## Validation

Two runs, both Bistro on the same machine (i9-12900H, 16 GB, Windows 11), both
with AO off and the Quality preset, one fresh process per cell.

The 2026-12-04 matrix, 1920x1200 fullscreen, frame generation off, 45 s per
cell, before the DX12 bindless fix:

| GPU | Backend | Off | FSR 3.1 | FSR 4 | Provider |
| --- | --- | ---: | ---: | ---: | --- |
| RX 6850M XT | DX12 | 38.5 | 39.0 | **41.1** | 4.1.2 |
| Iris Xe | DX12 | 4.2 | 4.2 | 6.7 | 3.1.6 |
| RTX 3050 Ti | DX12 | 31.4 | 24.1 | 25.4 | 3.1.6 |

The Intel and NVIDIA cells are the reason for the strictness. They have
numbers because the FSR 4 cell then ran AMD's 3.1.6 provider under the FSR 4
name (the log recorded the provider as 3.1.6), and 3.1.6 is not FSR 4. Those
cells now report unavailable instead of measuring a stand-in.

After the DX12 fixes of 2026-12-05, 1920x1200, 8 s warm-up and 10 s measured:

| GPU | Backend | Native | FSR 3.1 | FSR 4 | XeSS |
| --- | --- | ---: | ---: | ---: | ---: |
| RX 6850M XT | DX12 | 70.1 | 73.1 | 60.1 | 78.3 |
| RX 6850M XT | Vulkan | 74.6 | 75.9 | n/a | n/a |

FSR 4 runs on its own command list, so its pass cost is not in Bevy's timed
passes; these are whole-frame numbers, not a pass timing.

What they say:

- On RDNA 2, FSR 4 4.1.2 costs more than it saves: 60.1 against 70.1 native.
  No profile was taken, so the split between the model's cost and the
  submission is not established here; what is established is the frame rate,
  and `docs/remaining-work.md` records the same conclusion. FSR 3.1 or XeSS is
  the recommendation on that GPU.
- Native AA is not a free comparison: 29.6 FPS on the pre-fix build against
  38.5 with no upscaler, because it reconstructs a full-resolution picture
  rather than rendering one. It is an anti-aliasing mode, not a performance
  mode.
- RDNA 3 and RDNA 4 were not available to test. The 4.x model is the reason to
  expect better there, but that is an expectation, not a measurement.
- Vulkan is `n/a` by construction, not by driver support (see below).

## Why strict

FSR 3.1.6 is a different algorithm from 4.x: analytical rather than learned,
and the same family as the WGSL port (3.1.4) this workspace already ships for
every GPU. If the FSR 4 setting quietly ran it, a settings menu would claim a
technique the player is not getting, and every FSR 4 comparison in these docs
would be measuring 3.1.6. Reporting the provider costs one string and keeps
the name honest. It also makes the failure mode obvious: a GPU that cannot run
FSR 4 gets FSR 3.1 or XeSS, chosen deliberately, rather than a silent
substitution.

## What is not here

- **Vulkan.** `fsr-sdk` 0.3 has no Vulkan backend; its reserved `vulkan`
  feature deliberately fails to compile. AMD's SDK 2.4 does ship
  `amd_fidelityfx_upscaler_vk.dll` and a Vulkan loader in
  `Kits/FidelityFX/signedbin`, so the runtime exists; what is missing is a
  binding and the hand-off from a `wgpu-hal` Vulkan device. `support_matrix.md`
  now says "not wired (no Vulkan backend in `fsr-sdk`)" in the Vulkan row,
  which is true of this integration, not of the vendor SDK.
- **Frame generation.** FSR 4's is not wired, and the FSR 3.1 path is WGSL, not
  this runtime.
- **Sharpening, dynamic resolution, tuning parameters, the debug view.** The
  creation options keep their defaults; none of it is exposed.
- **An explicitly pinned provider.** The integration takes AMD's default.
  `fsr-sdk` can enumerate providers and request FSR 4 with
  `select_provider(..., FsrChoice::Fsr4)` and `with_provider`; that would fail
  at creation rather than after it. The name check was kept because it also
  produces the reason a menu shows.
- **The HDR creation flag.** `UpscalerOptions::set_high_dynamic_range` is left
  off and the input colour space stays at its linear default, while the colour
  is `RGBA16F` scene-linear before tonemapping. Nothing here has been compared
  against a reference for highlight handling; if a scene with very bright
  highlights clips, that flag is the first thing to try.

## When it does not run

| Message | Cause | What to do |
| --- | --- | --- |
| `FSR 4 runtime not found: deploy ...` | no DLL in any search path; reported as a failure (`fsr4_runtime_missing`), not as unavailable | build with `auto-install` (the demo's default), ship both DLLs beside the executable, or set `BEVY_RENDER_TARGETS_FSR4_DLL` |
| `FSR 4 needs a DirectX 12 device` | Vulkan or Metal device | run DX12 |
| `AMD's runtime only offers FSR 3.1.6 ...` | non-AMD GPU, or AMD GPU the runtime will not run 4.x on | expected; use FSR 3.1, XeSS or DLSS |
| ``not compiled in (enable the `fsr4` feature)`` | build without the feature | enable `fsr4` (Windows only) |
| `DirectX 12 only` | non-Windows build | use FSR 3.1 or MetalFX |

All of these leave the camera rendering at native resolution with the reason in
`UpscalerStatus::fsr4`, so a menu can show it and the frame is still correct.

## Updating the runtime

The provider name is the only compatibility signal this integration reads. When
moving to a newer SDK or wrapper, check, in order:

1. the DLL pair still loads and `provider()` still returns a name;
2. the RX 6850M XT still reports 4.1.2 (or newer 4.x);
3. Intel and NVIDIA still report 3.1.6 and are still refused;
4. the DX12 matrix cells still run, with the same quality preset.

If AMD changes which provider the loader selects by default, `Auto` changes
with it, because nothing here pins a provider. That is the intended behaviour
for a player-facing default, and the reason the provider is reported rather
than assumed.

## Licence

FSR 4's runtime is AMD's, free to use and not open source; ship the signed DLLs
under the AMD FSR SDK licence. The SDK is not in the repository, and packages
carry the DLLs only when the developer who builds them supplies the SDK.
`fsr-sdk` and `fsr-sdk-sys` are MPL-2.0. The texts are in
`THIRD_PARTY_LICENSES.md`; FSR 3.1, the WGSL path, stays MIT and needs no
runtime at all.
