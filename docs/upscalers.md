# Choosing an upscaler

Six upscalers are implemented, plus TAA and off. Which one to offer depends on
the GPU, the graphics API and the vendor runtime that is actually installed.
The integration never substitutes one for another: a technique that cannot run
keeps its selection, renders at native resolution and reports the reason.

| Technique | Runs on | Runtime | Choose it for |
| --- | --- | --- | --- |
| FSR 1 | Vulkan, DX12, Metal | none | The weakest GPUs, spatial-only upscaling, and DX12 machines where a temporal technique costs more than it saves |
| FSR 3.1 | Vulkan; DX12 with static DXC | none | A cross-vendor temporal upscaler on any modern GPU |
| FSR 3.1 Frame Generation | The same | none | x2 frame generation without a vendor DLL |
| FSR 4.1.2 | DX12 | AMD's signed runtime | Radeon GPUs where AMD's runtime reports a 4.x provider |
| DLSS Super Resolution | Vulkan and DX12 on Windows; Vulkan on Linux | NVIDIA's SDK at build time | RTX GPUs |
| DLSS Frame Generation | The same | NVIDIA's SDK at build time | RTX 40 and later; x2 measured, up to x4 wired |
| DLSS Ray Reconstruction | Vulkan | NVIDIA's SDK at build time | Denoising Solari on RTX |
| XeSS 3.0.2 | DX12 and Vulkan on Windows | Intel's signed runtime | Intel Arc and Xe GPUs, with DP4a on other vendors |
| MetalFX | Metal on macOS | part of macOS | Apple Silicon |
| TAA | every backend | none | Denoising when no upscaler runs |
| Off | every backend | none | Native resolution |

The platform and validation cells for each are in
[support_matrix.md](support_matrix.md). Measurements are in each upscaler's own
document: [fsr1.md](fsr1.md), [fsr31.md](fsr31.md), [fsr4.md](fsr4.md),
[xess.md](xess.md), [dlss.md](dlss.md) and [metalfx.md](metalfx.md).

## Requirements

- **FSR 1** needs nothing beyond wgpu compute.
- **FSR 3.1** needs wgpu's `SUBGROUP` feature. Vulkan exposes it directly; on
  DX12 wgpu exposes it only through DXC, so a DX12 build needs the `dxc`
  feature or a `dxcompiler.dll` next to the executable.
- **FSR 4** needs DX12 and AMD's runtime. The integration asks AMD's loader
  which provider it selected and refuses anything that is not 4.x, naming the
  provider it would have used. Intel machines are therefore reported as
  unavailable, not served FSR 3.1 under the FSR 4 name.
- **DLSS** needs an RTX GPU, NVIDIA's SDK linked at build time, a project UUID,
  and its runtime DLLs next to the executable. On DX12 the app must also set
  `RenderPlugin::render_creation` to `bevy_upscalers::render_creation`, because
  DLSS takes part in device creation. The `dlss` feature enables Bevy's raw
  Vulkan init, which does not build on macOS.
- **XeSS** needs Intel's runtime and, on Intel GPUs, a driver that exposes it:
  driver 32.x or later. A laptop maker's older driver package returns
  `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`. Its Vulkan path needs the same raw
  Vulkan init and the `wgpu-hal` patch.
- **MetalFX** is part of macOS. The temporal scaler needs macOS 13; the
  denoised scaler needs macOS 26.
- **MSAA must be off** for every temporal upscaler, and TAA must not run under
  one. The camera component removes TAA while an upscaler is active and
  restores it when the upscaler stops or cannot run.

## Integration

Use `bevy_render_targets` when the project also wants AO, lighting selection,
the policy layer and one settings model:

```rust
use bevy::prelude::*;
use bevy_render_targets::{RenderExtrasPrePlugin, RenderExtrasPlugin, RenderFeatures};

App::new()
    .add_plugins(RenderExtrasPrePlugin)   // before DefaultPlugins
    .add_plugins(DefaultPlugins)
    .add_plugins(RenderExtrasPlugin)      // after DefaultPlugins
    .run();

commands.spawn((Camera3d::default(), RenderFeatures::default()));
```

Use `bevy_upscalers` alone when only upscaling and frame generation are
needed. Its [README](../crates/bevy_upscalers/README.md) covers the camera
components, the quality presets and frame generation.

Do not enable Bevy's own `bevy/dlss` feature at the same time. Bevy's path is
Vulkan-only and uses a different device-creation hook; two DLSS integrations in
one process is not a supported arrangement.

## Runtime files

The vendor DLLs are not part of the repository or of a package unless they are
found at packaging time. For development, `scripts/fetch_vendor_sdks.ps1`
downloads the AMD, Intel and NVIDIA runtimes into `vendor/`, and
`scripts/stage_vendor_runtimes.ps1` copies them next to a development build.
`cargo xtask dist` copies what it finds in `vendor/` and in the build's
cache. On Windows x64 a build with `auto-install` (which `bevy_render_targets`'
`fsr4` and `xess` features turn on) provisions the FSR 4 and XeSS runtimes
into `target/vendor-runtimes/` itself. The game finds them there. A machine
without a runtime lists that upscaler as unavailable with the reason. For FSR 4
and XeSS the status also says the runtime is missing
(`UpscalerStatus::runtime_missing`), and the benchmark counts that cell as
failed.

DLSS is the exception at build time: the `dlss` feature links NVIDIA's static
loader, so the SDK is downloaded into `target/` by the build script (pinned by
SHA-256) unless `DLSS_SDK` names a checkout.

## Ordering

Render AO at render resolution, apply it to the ambient path before the
upscaler, and let the upscaler reconstruct at output resolution. Solari pairs
the same way; the measured pairings are in
[solari-denoising.md](solari-denoising.md).

## Notes

- Frame generation needs one camera per window, and everything drawn after
  post-processing counts as UI. The `protect_ui` setting keeps it still at the
  cost of a frame copy.
- Upscalers are built in the background. Until one exists, and while a window
  is resized, the camera renders at full resolution.
- The reported reason for an unavailable technique comes from the vendor
  runtime or from the compatibility gate, not from a list of GPU names.
