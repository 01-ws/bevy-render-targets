# Upscaler integration notes

Status as of **December 2026**. Vendor versions move quickly; verify the current
release notes and license terms before shipping.

## TL;DR

| Goal | Use today |
| --- | --- |
| Best open / cross-vendor starting point | **AMD FSR 3.1.6** (MIT, WGSL, any SM 6.2 GPU; Vulkan, or DX12 with DXC for subgroups) |
| Best AMD quality | **AMD FSR Upscaling 4.1.2** (FSR SDK 2.4; RX 6000/7000/9000; DX12 + Vulkan; falls back to FSR 3.1.6 elsewhere) |
| Best NVIDIA quality | **NVIDIA DLSS 4.5 Super Resolution** (DLSS SDK 310.9.16 / Streamline 2.14.16; RTX 20+) |
| Best Intel quality | **Intel XeSS 3.0.2** (XeSS-SR DP4a on SM 6.4; XMX on Arc; XeSS-FG/XeLL) |
| Apple Silicon | **MetalFX** via `bevy_metalfx` 0.5 (Spatial/Temporal, macOS 13+) |
| Fastest Bevy 0.20 test path | our `bevy_upscalers` crate (FSR 3.1/4 + XeSS + DLSS; Vulkan/DX12) |

> **New workspace (December 2026):** validation moves to Intel Xe + AMD GPUs.
> DLSS and MetalFX results below are historical (RTX 4090); FSR 3.1, FSR 4.1.2
> and XeSS become the active work. The hardware-specific order and acceptance
> criteria are in [`remaining-work.md`](remaining-work.md).
>
> FSR 4.1.2 and XeSS 3 are now wired as native DX12 paths in the local
> `bevy_upscalers` crate (`fsr4` and `xess` features). FSR 3.1 remains the WGSL
> cross-vendor path, including Vulkan. The SDKs are not in the repository:
> `scripts/fetch_vendor_sdks.ps1` fetches them into `vendor/`, and
> `scripts/stage_vendor_runtimes.ps1` stages the runtime DLLs.

For a commercial release, a practical minimum is:

1. **FSR 3.1.6** as the always-available cross-vendor upscaler.
2. **DLSS 4.5** on NVIDIA RTX.
3. **FSR Upscaling 4.1.2** on supported AMD GPUs (falls back to FSR 3.1).
4. **MetalFX** on Apple Silicon.
5. **XeSS 3** only if you specifically want Intel Arc's XMX path; FSR 3.1
   already covers Intel GPUs as a fallback.

## Validated integration (RTX 4090, December 2026)

`bevy_render_targets` wires our `bevy_upscalers` crate (FSR 3.1 / FSR 4 /
XeSS / DLSS) into the renderer lab. Results on the available RTX 4090:

| Feature | Vulkan | Direct3D 12 |
| --- | --- | --- |
| FSR 3.1 upscaling | Works | Works with static DXC |
| DLSS Super Resolution | Works | Works |
| DLSS Frame Generation (x2) | Works | Works |
| TAA removed while upscaling | Works | Works |

FSR 3.1 requires the wgpu `SUBGROUP` feature. Vulkan exposes it directly. On
DX12 wgpu can expose it only with DXC (FXC cannot compile subgroup shaders).
The `full` feature enables Bevy's statically-linked DXC, and with that FSR 3.1
is available and renders on DX12. A `dlss`-only build without DXC falls back to
off for FSR on DX12. The AMD FSR SDK supports DX12; the limitation was the
FXC-only compiler path, not FSR itself.

DLSS runtime discovery:

- `cargo run` sets `CARGO_MANIFEST_DIR`, so `bevy_upscalers` finds the
  auto-installed SDK at `target/dlss-sdk/v310.9.16`.
- A directly launched executable needs the two runtime DLLs
  (`nvngx_dlss.dll`, `nvngx_dlssg.dll`) next to it, or
  `DlssSettings::library_paths` pointing at the SDK's
  `lib/Windows_x86_64/rel` directory.
- On DX12, set `RenderPlugin::render_creation` to
  `bevy_upscalers::render_creation` before `DefaultPlugins`; DLSS participates
  in device creation there.
- A DLSS project id is required. `bevy_render_targets` exposes
  `DLSS_PROJECT_ID`; applications should replace it with their own stable UUID.

## Version and compatibility matrix

### NVIDIA DLSS

| Item | Current |
| --- | --- |
| Latest | DLSS 4.5, DLSS SDK **310.9.16**, Streamline **2.14.16** (Oct 2026) |
| Super Resolution | RTX 20 series and newer |
| Frame Generation | RTX 40 series and newer |
| Multi Frame Generation | RTX 50 series (DLSS 4.5 adds Dynamic MFG / 6X MFG) |
| Ray Reconstruction | RTX 20 series and newer (DLSS 4/4.5 transformer models) |
| Backends | DX11/DX12/Vulkan via Streamline; Bevy's built-in DLSS is Vulkan-only |
| License | Proprietary, free SDK; developer account/license acceptance; ship runtime DLLs, do not redistribute the SDK |

Integration notes:

- The official Bevy 0.20 path is `bevy_anti_alias::dlss` (`bevy/dlss` feature),
  backed by `dlss_wgpu`. It is Vulkan-only (Windows/Linux), requires
  `DLSS_SDK`, the Vulkan SDK, and clang, and needs a `DlssProjectId`.
- If you need DX12 DLSS, use `bevy_upscalers`'s `dlss` feature or integrate
  Streamline/NGX directly.
- DLSS Super Resolution needs color, depth, motion vectors, jitter, and
  exposure. Bevy's DLSS component requires `DepthPrepass`,
  `MotionVectorPrepass`, `TemporalJitter`, `MipBias`, and `Hdr`.
- If you use DLSS, remove TAA; do not stack two temporal filters.

### AMD FSR

| Item | Current |
| --- | --- |
| Latest | **FSR Upscaling 4.1.2** in AMD FSR SDK **2.4** (Oct 2026) |
| Broad fallback | **FSR 3.1.6** analytical upscaler |
| FSR 4.1.2 GPUs | Radeon RX 6000/7000/9000, select Ryzen AI / Z2; SM 6.6 |
| FSR 3.1.6 GPUs | SM 6.2 or newer, any vendor (NVIDIA, Intel, AMD) |
| Backends | DX12 and Vulkan (SDK 2.4 has Vulkan at feature parity) |
| License | FSR 3.1 is MIT/open source (FidelityFX SDK 1.1.4). FSR 4.1.2 uses free, prebuilt signed AMD DLLs; not open source. |

Integration notes:

- The FSR API introduced in FSR 3.1 is reused by FSR 4.1.2, and the loader
  automatically falls back to FSR 3.1.6 on unsupported hardware. That makes
  "FSR 4.1 with FSR 3.1 fallback" a good single code path.
- FSR 3.1.6 is the easiest vendor upscaler to ship: MIT-licensed, source
  available, and it runs on any modern GPU. `bevy_upscalers` ships a WGSL FSR
  3.1 implementation with no SDK or native DLLs.
- FSR 4.1.2 is **not** turnkey in Bevy yet. It requires the AMD FSR SDK 2.4
  signed DLLs and a custom native integration (or a future community plugin).

### Intel XeSS

| Item | Current |
| --- | --- |
| Latest | **XeSS 3.0.2** (SDK 3.0.2, Jul 2026) |
| Super Resolution | XeSS-SR: any GPU with SM 6.4 / DP4a; XMX path on Intel Arc |
| Frame Generation | XeSS-FG: Arc, and non-Intel GPUs with SM 6.4 (XeSS 2.1+) |
| Low latency | XeLL: Arc; non-Intel when combined with XeSS-FG |
| Backends | DX12 and Vulkan (check the SDK's exact per-feature matrix) |
| License | Free SDK, closed-source binaries, custom Intel license (GitHub reports NOASSERTION); ship binaries per Intel terms |

Integration notes:

- There is no mature Bevy 0.20 XeSS plugin at this time. You would need a
  native FFI integration using wgpu's underlying DX12/Vulkan handles, plus
  XeSS resource/barrier handling. This is a custom renderer task, not a drop-in
  crate.
- XeSS-SR's DP4a path works on NVIDIA/AMD too, but DLSS/FSR are usually better
  choices there. XeSS's main advantage is the XMX path on Intel Arc.
- Use **XeSS Inspector** to validate inputs, markers, and frame dumps.
- If Intel Arc support is not a hard requirement, FSR 3.1 already gives Intel
  users a working upscaler. XeSS can be a later quality upgrade.

### Apple MetalFX (Mac Silicon)

| Item | Current |
| --- | --- |
| Bevy crate | `bevy_metalfx` **0.5.0** (Oct 2026), Bevy 0.20 |
| Modes | MetalFX Spatial and Temporal (macOS 13+); frame interpolation experimental (macOS 26+) |
| License | MIT OR Apache-2.0 (crate); MetalFX is an Apple framework |
| Backend | Metal / Apple Silicon |

Integration notes:

- `bevy_metalfx` is a drop-in Bevy 0.20 plugin. It renders at a reduced
  resolution and runs MetalFX Spatial/Temporal before final composition.
- The docs caution that on light scenes MetalFX can be slower than native
  rendering because of its fixed cost. Benchmark on your target M-series
  hardware rather than assuming a win.
- DLSS is NVIDIA-only and XeSS is Intel/Windows-focused, so MetalFX is the
  practical Mac Silicon path. A WGSL FSR 3.1 port is possible in principle but
  is not the same as a vendor-supported MetalFX integration.

### TAA / SMAA / FXAA

Bevy has built-in TAA, SMAA, and FXAA. These are not vendor upscalers:

- **TAA** is a good way to denoise CORTAO when you do not yet have an upscaler.
- When you enable DLSS/FSR/MetalFX temporal upscaling, remove TAA to avoid
  double temporal filtering.
- SMAA/FXAA are spatial antialiasing, not temporal upscalers; they do not
  replace TAA's denoising role.

## Bevy integration options

### 1. `bevy_upscalers` (our own integration)

Our `bevy_upscalers` crate targets Bevy 0.20 / wgpu 30 and provides:

- FSR 3.1 upscaling and frame generation in WGSL (any GPU, Vulkan/DX12, no
  SDK). It needs `SUBGROUP`; Vulkan exposes it directly, and DX12 needs DXC
  (enable Bevy's `statically-linked-dxc` feature or ship `dxcompiler.dll`).
- DLSS Super Resolution and Frame Generation (NVIDIA RTX, Vulkan/DX12)
- `Upscaling` / `FrameGeneration` camera components
- `FrameGenSupport` for building a settings menu

For FSR only (no vendor SDK):

```toml
[dependencies]
bevy_upscalers = { path = "crates/bevy_upscalers" }
```

For FSR 4/XeSS and DLSS, enable the matching features:

```toml
[dependencies]
bevy_upscalers = { path = "crates/bevy_upscalers", features = ["fsr4", "xess"] }
# DLSS additionally: features = ["dlss", "auto-install"]
```

`auto-install` downloads the DLSS SDK at build time under NVIDIA's license;
alternatively set `DLSS_SDK` to a local DLSS 310.9 checkout.

```rust
use bevy::prelude::*;
use bevy_upscalers::prelude::*;

fn main() {
    App::new()
        // Before DefaultPlugins: DLSS participates in device creation.
        .add_plugins(FrameGenPlugin::new(FrameGenSettings::with_dlss(
            "your-stable-project-uuid",
        )))
        .add_plugins(DefaultPlugins.set(bevy::render::RenderPlugin {
            // Required for DLSS on DX12.
            render_creation: bevy_upscalers::render_creation(default()),
            ..default()
        }))
        .add_systems(Startup, setup)
        .run();
}

fn setup(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Msaa::Off,
        DepthPrepass,
        MotionVectorPrepass,
        Upscaling::default(),
        FrameGeneration::default(),
    ));
}
```

The crate's `examples/showcase.rs` is the quickest test bed:

```text
cargo run --release --example showcase
```

Use `FrameGenSupport` to show only the techniques the current machine supports.

### 2. Bevy's built-in DLSS (official, Vulkan-only)

Bevy 0.20's `bevy_anti_alias::dlss` supports DLSS Super Resolution and DLSS-RR
4.5. It is Vulkan-only and requires the NVIDIA DLSS SDK, Vulkan SDK, and clang.

```toml
bevy = { version = "0.20.1", features = ["dlss"] }
```

```rust
use bevy::anti_alias::dlss::{Dlss, DlssProjectId, DlssSuperResolutionSupported};

app.insert_resource(DlssProjectId(/* your own UUID */));

commands.spawn((
    Camera3d::default(),
    Msaa::Off,
    Dlss::default(),
));
```

Check `Option<Res<DlssSuperResolutionSupported>>` before offering DLSS in
settings. This path does **not** give you DX12 or Metal DLSS.

### 3. AMD FSR 4.1.2 (implemented on DX12)

FSR 4.1.2 is implemented in `crates/bevy_upscalers` through `fsr-sdk` and AMD's
signed DX12 runtime. It is not a stock crates.io plugin, but the integration
path is now wired:

1. Download AMD FSR SDK 2.4.
2. Ship the signed FSR loader/upscaler DLLs.
3. Integrate the FidelityFX FSR API using the DX12/Vulkan device and resources.
4. Feed render-resolution color, depth, motion vectors, jitter, and exposure.
5. Let the loader fall back to FSR 3.1.6 on unsupported GPUs.

This is a custom native interop task. Budget for resource state tracking,
queue synchronization, and testing across AMD architectures.

### 4. Intel XeSS 3.0.2 (implemented on DX12)

XeSS 3 is implemented in `crates/bevy_upscalers` as a direct `libxess.dll` FFI
path. It is not a stock crates.io plugin, but the integration path is wired:

1. Download the Intel XeSS SDK.
2. Ship the XeSS runtime libraries under Intel's terms.
3. Create XeSS contexts from the DX12/Vulkan device.
4. Provide color, depth, motion vectors, jitter, and responsive-mask inputs.
5. Validate with XeSS Inspector.

If you only need "an upscaler on Intel", FSR 3.1 already works there. Add XeSS
when you specifically want the XMX quality path on Arc.

## CORTAO ordering with upscalers

CORTAO is noisy by design and expects temporal denoising. The production frame
order should be:

```text
render at render resolution
    -> prepass (depth, normals, motion vectors)
    -> CORTAO AO at render resolution
    -> apply AO to ambient/indirect lighting
    -> temporal upscaler (DLSS / FSR / MetalFX)
    -> post-process, UI, output
```

Important details:

- **Do not** ship the demo composite pass as your final AO application. It
  multiplies the full-screen color and runs in Bevy's `PostProcess` set; the
  upscalers run earlier in the frame. For production, use
  `CortaoViewResources::filtered_output` and apply AO to the ambient path
  before the upscaler.
- Keep `Msaa::Off`.
- `Cortao` already requires `DepthPrepass` and `NormalPrepass`. Add
  `MotionVectorPrepass` for temporal upscalers.
- Remove TAA when using a temporal upscaler.
- Camera cuts, teleports, and large lighting changes should reset upscaler
  history (DLSS/FSR/MetalFX all expose reset mechanisms).
- Render AO at render resolution, not output resolution, so the upscaler can
  reconstruct it consistently.

## Testing checklist

1. **FSR 3.1** on NVIDIA, AMD, and Intel GPUs. It is the easiest cross-vendor
   baseline and needs no vendor SDK.
2. **DLSS** on RTX 20/30/40/50, Vulkan and DX12. Check quality modes and
   history reset on camera cuts.
3. **FSR 4.1.2** on RX 6000/7000/9000; verify that unsupported GPUs fall back
   to FSR 3.1.6.
4. **XeSS 3** on Intel Arc (XMX) and at least one NVIDIA/AMD GPU (DP4a) if you
   integrate it.
5. **MetalFX** on M1–M5 Macs, spatial and temporal modes, with UI/HDR.
6. Test **thin geometry, alpha-tested foliage, particles, transparents, and UI**
   for ghosting and disocclusion artifacts.
7. Compare **native vs upscaled** at fixed camera positions and in motion.
8. Profile with NVIDIA Nsight, AMD Radeon GPU Profiler, Intel GPA/XeSS
   Inspector, and Xcode GPU capture.

## Links

- DLSS: <https://developer.nvidia.com/rtx/dlss>
- DLSS SDK releases: <https://github.com/NVIDIA/DLSS/releases>
- Streamline: <https://github.com/NVIDIA-RTX/Streamline/releases>
- AMD FSR SDK: <https://gpuopen.com/amd-fsr-sdk/>
- FidelityFX SDK: <https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/releases>
- Intel XeSS: <https://github.com/intel/xess/releases>
- Local `bevy_upscalers` crate: `crates/bevy_upscalers`
- Bevy `bevy_metalfx`: <https://docs.rs/bevy_metalfx/latest/bevy_metalfx/>

## Licensing summary

| Technology | Cost | Source | Redistribution |
| --- | --- | --- | --- |
| FSR 3.1.6 | Free | MIT / open source | Yes, under MIT |
| FSR Upscaling 4.1.2 | Free | Prebuilt signed AMD DLLs | Per AMD FSR SDK license |
| DLSS 4.5 | Free | Proprietary SDK | Ship runtime DLLs per NVIDIA license; do not redistribute SDK |
| XeSS 3 | Free | Proprietary SDK | Per Intel XeSS SDK license |
| MetalFX | Free | Apple framework | macOS-only |

"Free" here means no royalty/fee; it does not mean all of them are open source.
FSR 3.1 is the only fully open, source-available option in this group.
