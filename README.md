# bevy-render-targets

Renderer feature targets for Bevy 0.20: four ambient occlusion techniques,
temporal upscaling through FSR, DLSS, XeSS and MetalFX, and ray-traced lighting
with Solari. Every target is a Cargo feature, selected per camera at runtime,
and validated in the Bistro scene that ships with this repository.

The project does not fork Bevy. It depends on the published `bevy = "0.20.1"`
crate and adds compute passes, render systems and vendor SDK bridges through
Bevy's public renderer API. Three small patches in `patches/` fix wgpu and Bevy
behaviour the demo depends on ([patches/README.md](patches/README.md)); the
crates work without them.

## What is here

| Crate | What it does |
| --- | --- |
| `bevy_cortao` | CORTAO ambient occlusion, the root package. Portable WGSL, no vendor code. |
| `bevy_render_targets` | AO, upscaler and lighting selection per camera, the ambient-only AO bridge, the vendor SDK wiring, and `RenderTargetPolicy`. |
| `bevy_upscalers` | Frame generation and upscaling: FSR 1, FSR 3.1, FSR 4, DLSS, XeSS and MetalFX. |
| `bevy_render_launcher` | The launcher that ships with a game: picks the GPU and graphics API. Reusable for any Bevy game. |
| `bistro_demo` | The validation scene, live settings panel, camera tooling and benchmark. |
| `bistro_texprep` | Prepares the Bistro assets (mip chains, normal map handling). |
| `xtask` | `cargo xtask dist`: the release build and package. |

## Implemented technologies

Status words mean:

- **Validated**: it ran on the hardware and backend named in
  [docs/support_matrix.md](docs/support_matrix.md).
- **Implemented**: the code is complete, but it has not run on that hardware
  yet.
- **Planned**: committed to in [docs/targets.md](docs/targets.md), not built.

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
HBAO+ (the NVIDIA library) is approved for DX12 only and not built yet.
Algorithm details, settings and measurements for CORTAO are in
[docs/cortao.md](docs/cortao.md).

### Upscaling and frame generation

| Feature | Implementation | Status |
| --- | --- | --- |
| [FSR 1](docs/fsr1.md) | `bevy_upscalers` (WGSL: TAA, EASU, RCAS) | Validated on Vulkan, DX12 and Metal. No vendor runtime. |
| [FSR 3.1](docs/fsr31.md) | `bevy_upscalers` and `sp-fidelity` (WGSL) | Validated on Vulkan, and on DX12 with static DXC. No AMD DLL. Frame generation is x2. |
| [FSR 4.1.2](docs/fsr4.md) | AMD FSR SDK 2.4 runtime (DX12) | Validated on RDNA 2. Reported unavailable where AMD's runtime has no FSR 4 provider. |
| [DLSS 4.5 Super Resolution](docs/dlss.md) | NVIDIA DLSS SDK 310.9.16 through our NGX binding | Validated on Vulkan and DX12 (RTX 4090). |
| [DLSS Frame Generation](docs/dlss.md) | Same | Validated on Vulkan and DX12, x2, RTX 40 and later. |
| [DLSS Ray Reconstruction](docs/dlss.md) | Same binding, as a Solari denoiser | Implemented; not yet validated on an RTX GPU. |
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
reported instead. Its denoisers are selected separately: off, [SVGF](docs/svgf.md) (WGSL, runs
anywhere Solari runs), DLSS Ray Reconstruction and MetalFX's denoised scaler.
See [docs/solari-denoising.md](docs/solari-denoising.md).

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
included (`assets/`, 1.9 GB, CC BY 4.0, see [assets/README.md](assets/README.md)).
The vendor SDKs are not; they are optional and every developer fetches them
from the vendor.

1. **Rust**, stable, 1.97.1 or later. On Windows the MSVC toolchain with Visual
   Studio's C++ workload (`cargo xtask dist` also takes the Visual C++ runtime
   DLLs from that install); on macOS the Xcode command line tools.
2. **Run the demo:**
   `powershell -ExecutionPolicy Bypass -File scripts\run_bistro.ps1` on Windows,
   or the three lines under [Run the demo](#run-the-demo) on any OS.
3. **Optional, FSR 4, XeSS and DLSS:** their runtime DLLs come from AMD, Intel
   and NVIDIA. `scripts\fetch_vendor_sdks.ps1` downloads them into `vendor/`,
   or you place them there by hand; [vendor/README.md](vendor/README.md) has
   both routes. Without them those three are listed as unavailable and
   everything else works.
4. **Package:** `cargo xtask dist` writes `dist/Bistro` (`dist/Bistro.app` on
   macOS), with the vendor DLLs it finds in `vendor/` and none otherwise.

Under git, the large asset files are Git LFS objects (`.gitattributes`): run
`git lfs install` before the first `git add`, and `git lfs pull` in a clone
whose assets came as pointer files.

### Run the demo

```powershell
# Optional: vendor runtimes into vendor/, then next to the development build.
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
AO-only example, `cargo run --example test_scene`: it orbits a set of objects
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

This builds the `dist` profile (fat LTO, stripped, every upscaler including
DLSS) and packages `dist/Bistro`. The package has nothing to run but two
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
ID and the hardened runtime, ready for notarisation, as described in
[docs/shipping.md](docs/shipping.md).

## The demo

`bistro_demo` is the Amazon Lumberyard Bistro exterior with every implemented
toggle in one build. The settings panel at the top right has one row per
setting, and each row lists only what this GPU and graphics API can run:
anti-aliasing and upscaler, upscaler quality, frame generation, ambient
occlusion, lighting, scene detail, sky, camera mode and five named static
cameras. Below the rows are sliders for the selected technique's parameters. A
performance HUD at the top left shows smoothed FPS, frame time and a graph.

Keys: `O` cycles AO, `U` cycles the upscaler, `Y` cycles quality, `F` toggles
frame generation, `1/2/3` select static cameras, `H` hides the settings panel,
`F1` hides the HUD, `Alt+F` cycles Walk/Fly, `Esc` opens the pause menu (Resume,
Run benchmark, Quit), `Alt+Enter` toggles borderless fullscreen.

The benchmark flies the camera tour once, about a minute, with the settings as
they are, and shows the average and 1% low frame rate. Asset setup, lighting and
material fixes, environment variables and known issues are in
[docs/bistro.md](docs/bistro.md).

## Validation

The current matrix was measured on an RTX 3050 Ti, an Intel Iris Xe and an AMD
RX 6850M XT on Windows (Vulkan and DX12), and on an Apple A18 Pro (Metal).
Earlier results came from an RTX 4090 and are marked historical. Per-technology
rows, platform cells and the reason for every "unavailable" are in
[docs/support_matrix.md](docs/support_matrix.md); frame rates are in
[docs/perf-baseline-2026-12-05.md](docs/perf-baseline-2026-12-05.md).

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
denoisers, needs no code of its own: the demo's panel lists only what those
return.

## Documentation

| Document | Contents |
| --- | --- |
| [docs/targets.md](docs/targets.md) | Every target, its source and status |
| [docs/support_matrix.md](docs/support_matrix.md) | Platform and feature matrix, plus recommended defaults |
| [docs/cortao.md](docs/cortao.md) | CORTAO: algorithm, settings, measurements |
| [docs/cacao.md](docs/cacao.md) | CACAO: adaptive horizon AO, the bridge, settings, measurements |
| [docs/hbao.md](docs/hbao.md) | HBAO: the 2008 algorithm in WGSL, blur, quality presets, cost |
| [docs/fsr1.md](docs/fsr1.md) | FSR 1: TAA, EASU and RCAS in WGSL, sharpness, history |
| [docs/fsr31.md](docs/fsr31.md) | FSR 3.1: the WGSL port, upscaling, frame generation, the present thread |
| [docs/dlss.md](docs/dlss.md) | DLSS: the NGX binding, Super Resolution, Frame Generation, Ray Reconstruction |
| [docs/xess.md](docs/xess.md) | XeSS: the runtime binding, DX12 and Vulkan paths, driver limits |
| [docs/fsr4.md](docs/fsr4.md) | FSR 4: AMD's runtime, provider selection, strictness, validation |
| [docs/metalfx.md](docs/metalfx.md) | MetalFX: temporal scaler, denoised scaler, settings, limits |
| [docs/svgf.md](docs/svgf.md) | SVGF: the Solari denoiser, its five dispatches, history, limits |
| [docs/solari-denoising.md](docs/solari-denoising.md) | Solari denoisers and ReSTIR |
| [docs/bistro.md](docs/bistro.md) | Demo assets, controls, lighting, known issues |
| [docs/upscalers.md](docs/upscalers.md) | Vendor versions, integration options, test checklist |
| [docs/shipping.md](docs/shipping.md) | Packaging, signing, vendor runtimes |
| [docs/perf-baseline-2026-12-05.md](docs/perf-baseline-2026-12-05.md) | Measurements |
| [docs/validation-matrix-2026-12-04.md](docs/validation-matrix-2026-12-04.md) | Upscaler validation run |
| [docs/roadmap.md](docs/roadmap.md) | Phased plan |
| [docs/remaining-work.md](docs/remaining-work.md) | Open work and hardware checklists |

## Licence

MIT, Copyright (c) 2026 ZERO ONE WORKS (01.ws, 01-ws). Third-party code, SDKs
and assets keep their own licences, including the CORTAO reference
implementation; see [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). Working
notes are in [CONTRIBUTING.md](CONTRIBUTING.md).
