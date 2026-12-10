# bevy-render-targets

The rendering-target layer for Bevy 0.20: four ambient occlusion techniques,
temporal upscaling through FSR, DLSS, XeSS and MetalFX, and ray-traced lighting
with Solari. Every target is a Cargo feature, selected per camera at runtime,
and validated in the Bistro scene that ships with this repository. The aim is
the rendering-target layer a Bevy project can depend on instead of wiring each
technique and vendor SDK itself.

The project does not fork Bevy. It depends on the published `bevy = "0.20.1"`
crate and adds compute passes, render systems and vendor SDK bridges through
Bevy's public renderer API. Five patched crates in `patches/` fix wgpu and Bevy
behaviour the demo depends on; the crates build against unpatched Bevy, with
the costs [CHALLENGES.md](CHALLENGES.md) records. That file lists the faults and
missing capabilities met in Bevy, wgpu, the vendor SDKs and the validation
asset, and how each is handled.

## What is here

| Crate | What it does |
| --- | --- |
| [`bevy_cortao`](docs/cortao.md) | CORTAO ambient occlusion (`crates/bevy_cortao`). Portable WGSL, no vendor code. |
| [`bevy_render_targets`](crates/bevy_render_targets/README.md) | AO, upscaler and lighting selection per camera, the ambient-only AO bridge, the vendor SDK wiring, and `RenderTargetPolicy`. |
| [`bevy_upscalers`](crates/bevy_upscalers/README.md) | Frame generation and upscaling: FSR 1, FSR 3.1, FSR 4, DLSS, XeSS and MetalFX. |
| [`bevy_render_launcher`](crates/bevy_render_launcher/README.md) | The launcher that ships with a game: picks the GPU and graphics API. Reusable for any Bevy game. |
| [`bistro_demo`](crates/bistro_demo/README.md) | The validation scene, live settings menus, camera tooling and benchmark. |
| [`bistro_texprep`](crates/bistro_texprep/README.md) | Prepares the Bistro assets (mip chains, normal map handling). |
| [`xtask`](xtask/README.md) | `cargo xtask dist`: the release build and package. |

## Implemented technologies

Status words mean:

- **Validated**: it has run on the hardware and backend recorded for it.
- **Implemented**: the code is complete, but it has not run on that hardware
  yet.
- **Planned**: decided, not built.

### Ambient occlusion

| Technique | Implementation | Status |
| --- | --- | --- |
| [CORTAO](docs/cortao.md) | This workspace (`bevy_cortao`) | Validated on Vulkan and DX12. The demo's default. |
| Bevy VBAO | Bevy `ScreenSpaceAmbientOcclusion` | Validated on Vulkan and DX12. |
| [CACAO](docs/cacao.md) | AMD FidelityFX CACAO, ported to WGSL | Implemented; smoke-tested on AMD, Intel and NVIDIA DX12. |
| [HBAO](docs/hbao.md) | Horizon-based AO as published in 2008, written here in WGSL | Implemented; run on AMD Vulkan and DX12, Intel and NVIDIA Vulkan, and Metal. |
| Off | n/a | A/B reference. |

One technique runs per camera. CORTAO, CACAO and HBAO write into Bevy's PBR
ambient path through an ambient-only bridge; Bevy VBAO keeps its own path.
HBAO+ (the NVIDIA library) is a DX12-only opt-in target, not built.
Algorithm details, settings and measurements for CORTAO are in
[docs/cortao.md](docs/cortao.md).

### Upscaling and frame generation

| Feature | Implementation | Status |
| --- | --- | --- |
| [FSR 1](docs/fsr1.md) | `bevy_upscalers` (WGSL: TAA, EASU, RCAS) | Validated on Vulkan, DX12 and Metal. No vendor runtime. |
| [FSR 3.1](docs/fsr31.md) | `bevy_upscalers` and `sp-fidelity` (WGSL) | Validated on Vulkan, and on DX12 with static DXC. No AMD DLL. Frame generation is x2. |
| [FSR 4.1.2](docs/fsr4.md) | AMD FSR SDK 2.4 runtime (DX12) | Validated on RDNA 2. Reported unavailable where AMD's runtime has no FSR 4 provider. |
| [DLSS 4.5 Super Resolution](docs/dlss.md) | NVIDIA DLSS SDK 310.9.16 through the NGX binding | Validated on Vulkan and DX12 (RTX 4090, RTX 3050 Ti). |
| [DLSS Frame Generation](docs/dlss.md) | Same | Validated on Vulkan and DX12, x2, RTX 40 and later. |
| [DLSS Ray Reconstruction](docs/dlss.md) | Same binding, as a Solari denoiser | Validated on an RTX 3050 Ti (Vulkan). |
| [XeSS 3.0.2](docs/xess.md) | Intel XeSS SDK 3.0.2 runtime | Validated on DX12 and Vulkan (Windows). Needs Intel driver 32.x or later. |
| [MetalFX](docs/metalfx.md) | Apple's `MTLFXTemporalScaler` through `objc2-metal-fx` | Validated on Metal (Apple A18 Pro). Part of macOS, nothing to ship. |
| TAA or off | Bevy `TemporalAntiAliasing`, native resolution | Default. TAA is removed while an upscaler runs and restored when it stops or is unavailable. |

Upscalers are never substituted for one another. A request that cannot run
keeps its selection, renders at native resolution, and reports the reason in
`UpscalerReasons` (the vendor runtime's own error, or the compatibility gate).
FSR 4 follows the same rule: no FSR 3.1 stand-in under the FSR 4 name.

### Lighting

`RenderFeatures::lighting` selects raster lighting (the default) or **Solari**,
Bevy's ray-traced lighting (`bevy_solari`, the `solari` feature). Solari needs a
device with ray queries and does not run on DX12 in wgpu 30, where the reason is
reported instead. Its denoisers are selected separately: off, [SVGF](docs/svgf.md)
(WGSL, runs anywhere Solari runs), DLSS Ray Reconstruction and MetalFX's
denoised scaler.

## Selecting features

Three layers decide what a camera can use:

| Layer | Decided by | When |
| --- | --- | --- |
| Compiled in | Cargo features (`upscaling`, `dxc`, `fsr4`, `xess`, `dlss`, `solari`, or `full`) | Build |
| Can run | The GPU, driver and API, reported through `RendererCapabilities` | Start, and while running |
| Offered | The application, through `RenderTargetPolicy` | Start, and while running |

```rust
use bevy::prelude::*;
use bevy_render_targets::{RenderExtrasPrePlugin, RenderExtrasPlugin, RenderFeatures};

App::new()
    .add_plugins(RenderExtrasPrePlugin)   // before DefaultPlugins
    .add_plugins(DefaultPlugins)
    .add_plugins(RenderExtrasPlugin)      // after DefaultPlugins
    .run();

// Per camera:
commands.spawn((Camera3d::default(), RenderFeatures::default()));
```

The application can withhold a target without rebuilding. A locked target is
reported as "disabled by the application", no menu lists it, and a camera that
had it selected renders without it:

```rust
use bevy_render_targets::{RenderTarget, RenderTargetPolicy, UpscalerTechnique};

app.insert_resource(
    RenderTargetPolicy::default()
        .lock(UpscalerTechnique::Dlss)
        .lock(RenderTarget::FrameGeneration),
);
```

The same list can come from `BEVY_RENDER_TARGETS_LOCK=dlss,solari,framegen`, from
`RenderTargetPolicy::from_names("dlss, solari")`, or from the launcher's
manifest. The names are under [Locking targets out](#locking-targets-out).

## Getting started

Everything needed to build and run is in this repository, the Bistro scene
included (`assets/`, 1.9 GB, CC BY 4.0). The vendor SDKs are not in the
repository. On Windows x64 the demo's default build provisions the pinned
FSR 4 and XeSS runtimes; DLSS is fetched by the `dlss` feature.

1. **Rust**, stable, 1.97.1 or later. On Windows the MSVC toolchain with Visual
   Studio's C++ workload (`cargo xtask dist` also takes the Visual C++ runtime
   DLLs from that install); on macOS the Xcode command line tools.
2. **Run the demo:**
   `powershell -ExecutionPolicy Bypass -File scripts\run_bistro.ps1` on Windows,
   or the three lines under [Run the demo](#run-the-demo) on any OS.
3. **FSR 4, XeSS and DLSS runtimes:** their DLLs come from AMD, Intel and
   NVIDIA. On Windows x64 the demo's default build downloads the pinned FSR 4
   and XeSS runtimes into `target/vendor-runtimes/` and checks their SHA-256
   (`auto-install`; `docs/fsr4.md`, `docs/xess.md`), as the `dlss` feature
   does for the DLSS SDK. `scripts\fetch_vendor_sdks.ps1` still downloads them
   into `vendor/`, or you place them there by hand. A benchmark on a machine
   where a runtime is missing reports that cell as failed, not as unavailable.
4. **Package:** `cargo xtask dist` writes `dist/Bistro` (`dist/Bistro.app` on
   macOS), with the vendor DLLs it finds in `vendor/` or the build's
   `target/vendor-runtimes/`, and none otherwise.

Under git, the large asset files are Git LFS objects (`.gitattributes`): run
`git lfs install` before the first `git add`, and `git lfs pull` in a clone
whose assets came as pointer files.

### Run the demo

```powershell
# Optional (the build provisions FSR 4 and XeSS on Windows x64 by itself):
# vendor runtimes into vendor/, then next to the development build.
powershell -ExecutionPolicy Bypass -File scripts/fetch_vendor_sdks.ps1
powershell -ExecutionPolicy Bypass -File scripts/stage_vendor_runtimes.ps1

# Build, set the asset and DLSS environment, launch.
powershell -ExecutionPolicy Bypass -File scripts/run_bistro.ps1
```

The script is equivalent to:

```powershell
cargo build -p bistro_demo --release
$env:BEVY_ASSET_ROOT = (Get-Location).Path
$env:CARGO_MANIFEST_DIR = $env:BEVY_ASSET_ROOT
.\target\release\bistro_demo.exe
```

Set `$env:WGPU_BACKEND = "dx12"` before launching to use DX12. For the smaller
AO-only example, `cargo run -p bevy_cortao --example test_scene`: it orbits a set of objects
and offers pass views (`Final`, `AO`, `Bent`, `Scene`), sliders and orbit
controls.

### Add it to your app

`bevy_render_targets` needs at least one feature. The default build has no
vendor SDK dependency.

```toml
[dependencies.bevy_render_targets]
path = "crates/bevy_render_targets"
features = ["full"]
```

| Feature | Adds |
| --- | --- |
| `upscaling` | FSR 3.1 and the upscaler plugin, no vendor runtime |
| `dxc` | Statically linked DXC, so FSR also compiles on DX12 |
| `fsr4` | FSR 4 through AMD's signed DX12 runtime |
| `xess` | XeSS through Intel's signed runtime (DX12 and Vulkan) |
| `dlss` | DLSS through NVIDIA's SDK, downloaded and linked at build time |
| `solari` | Bevy's ray-traced lighting |
| `full` | All of the above |

The plugin placement and the camera component are in
[Selecting features](#selecting-features). To use only the upscalers, the
`bevy_upscalers` crate has its own README and examples.

DLSS is the only feature that links a vendor library at build time. `build.rs`
downloads the pinned SDK with `curl` and checks every file's SHA-256, or uses
the checkout named by `DLSS_SDK`. It cannot be in a default feature set because
it also enables Bevy's raw Vulkan init, which does not build on Apple
platforms. `cargo xtask dist` enables `full` on Windows and Linux and leaves it
off on macOS.

### Package a release

```powershell
cargo xtask dist
```

This builds the `dist` profile (fat LTO, stripped, every upscaler the platform
can build; DLSS on Windows and Linux) and packages `dist/Bistro`. The package has nothing to run but two
executables:

| File | What it is |
| --- | --- |
| `launcher.exe` | What players start: pick the GPU and graphics API, then Play |
| `launcher.toml` | Which game it starts and which APIs it offers |
| `bistro_demo.exe` | The game; also runs on its own, with Bevy picking the GPU |
| `*.dll` | FSR 4, XeSS and DLSS runtimes found in `vendor/`, plus the Visual C++ runtime |
| `assets/` | Scene, textures, environment maps (without `bistro_texprep`'s backups) |
| `LICENSE`, `THIRD_PARTY_LICENSES.md`, `README.txt` | Licences and a short player readme |

`--no-build` packages what `target/dist` already has; `--clean` empties the
output folder first. With assets the package is about 2.3 GB. On macOS it is
`dist/Bistro.app`, signed ad hoc; `--sign <identity>` signs it with a Developer
ID and the hardened runtime, ready for notarisation.

## The demo

`bistro_demo` is the Amazon Lumberyard Bistro exterior with every implemented
toggle in one build. A menu bar at the top (General, Level, Graphics, Display,
Debug) has one row per setting, and each row lists only what this GPU and
graphics API can run: anti-aliasing and upscaler, upscaler quality, frame
generation, ambient occlusion, lighting, shadows and detail, sky, window,
vsync and FPS limit, camera mode and the named static cameras. Sliders under
the rows set the selected technique's parameters. The Debug menu switches
overlays and passes. A performance overlay at the top left shows smoothed
FPS, frame time and a graph.

Keys: `O` cycles AO, `U` cycles the upscaler, `Y` cycles quality, `F` toggles
frame generation, `1/2/3` select static cameras, `H` hides the menu bar,
`F1` toggles the performance overlay, `Alt+F` cycles Walk/Fly, `Esc` opens the pause menu (Resume,
Run benchmark, Quit), `Alt+Enter` toggles borderless fullscreen.

The benchmark flies the camera tour once, about a minute, with the settings as
they are, and shows the average and 1% low frame rate.

## Validation

The current matrix was measured on an RTX 3050 Ti, an Intel Iris Xe and an AMD
RX 6850M XT on Windows (Vulkan and DX12), and on an Apple A18 Pro (Metal). The
RTX 4090 is the 4K reference machine for image-quality captures; its earlier
DLSS results are marked historical. Per-technology results and the reason for
every "unavailable" are recorded with the measurements.

| Backend | Status |
| --- | --- |
| Vulkan (Windows, Linux, Steam Deck) | Validated |
| Direct3D 12 (Windows) | Validated |
| Metal (macOS, Apple Silicon) | Validated on an Apple A18 Pro |
| WebGPU | Implemented; not smoke-tested here |
| Direct3D 11 | Not supported: wgpu has no D3D11 backend |
| WebGL2 | Not supported: compute shaders are required |

**DX12 and bindless materials.** Upstream Bevy 0.20.1 turns bindless materials
off on every DX12 device, because its slab size of 2048 asks for more samplers
than D3D12's 2048-entry heap holds. Every material then gets its own bind group
and batch, which halved Bistro's frame rate on DX12. This workspace patches
`bevy_render` and `bevy_render_macros` so the slab size follows the device: 64
on DX12, 2048 on Vulkan. An app that uses these crates without the patch still
works, and keeps that DX12 cost.

## Locking targets out

Names for `RenderTargetPolicy::from_names`, `BEVY_RENDER_TARGETS_LOCK` and the
launcher manifest: `cortao`, `vbao`, `cacao`, `hbao`, `fsr1`, `fsr3`, `fsr4`,
`dlss`, `xess`, `metalfx`, `solari`, `dlss-rr`, `svgf`, `metalfx-denoiser`,
`framegen`. "Off" and raster lighting cannot be locked.

The policy is a resource, so a game can change it while running, for example
behind a beta switch. The environment variable adds to the application's
policy; it cannot unlock what the application locked. A menu built on
`RendererCapabilities::supports_ao`, `supports_upscaler` and
`supports_lighting`, and on `SolariDenoiserReasons::supports` for Solari's
denoisers, needs no code of its own: the demo's menus list only what those
return.

## Deep dives

Each technique has a technical note covering how it runs, its settings and its
measured results.

- [CORTAO](docs/cortao.md)
- [CACAO](docs/cacao.md)
- [HBAO](docs/hbao.md)
- [FSR 1](docs/fsr1.md)
- [FSR 3.1](docs/fsr31.md)
- [DLSS](docs/dlss.md)
- [XeSS](docs/xess.md)
- [FSR 4](docs/fsr4.md)
- [MetalFX](docs/metalfx.md)
- [SVGF](docs/svgf.md)

## Requirements

- **XeSS on Intel GPUs:** Intel graphics driver 32.0.101.7095 or later.
- **DLSS:** an RTX GPU with NVIDIA driver 596.49 or later.
- **FSR 4:** DX12, on a GPU that AMD's runtime gives its 4.x provider.
- **FSR 3.1 on DX12:** a build with the `dxc` feature.
- **Solari:** Vulkan or Metal, on a GPU with ray queries.
- **MetalFX:** macOS 13 or later; its denoiser, macOS 26.

## Licence

MIT, Copyright (c) 2026 ZERO ONE WORKS (01.ws, 01-ws). Third-party notices,
including the CORTAO reference implementation; see
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). Working notes are in
[CONTRIBUTING.md](CONTRIBUTING.md).
