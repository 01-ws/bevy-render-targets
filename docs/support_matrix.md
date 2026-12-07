# Support matrix and feature options

Status: **December 2026**, Bevy 0.20.1 / wgpu 30. The previous workspace had
only an RTX 4090; the current workspace adds Intel Xe and AMD hardware. Rows
marked *unvalidated* are implemented or planned but have not been run on that
platform.

> **New workspace (December 2026):** validation moves to Intel Xe + AMD
> hardware. The RTX 4090 results below are historical; DLSS cannot be
> revalidated there. MetalFX is validated on an Apple A18 Pro (MacBook Neo). See [`remaining-work.md`](remaining-work.md) for the
> hardware-specific checklist and acceptance criteria.

## New-workspace hardware

| GPU | Role | Status |
| --- | --- | --- |
| Intel Xe / Arc | XeSS 3 (XMX or DP4a), FSR 3.1, VBAO/CORTAO, CACAO/XeGTAO | Pending baseline |
| AMD RDNA 2/3/4 | FSR 4.1.2, FSR 3.1, CACAO, CORTAO/VBAO | Pending baseline |
| Integrated Xe / APU | Low-power profile; XeSS DP4a; practical-light cost check | Pending baseline |

## AO techniques

| AO | Source | Status | Notes |
| --- | --- | --- | --- |
| **CORTAO** | This workspace (`bevy_cortao`) | Implemented, validated Vulkan + DX12 | The Bistro demo's default. 16 rays, optionally for one pixel in four; noisy without temporal filtering; ambient-only bridge |
| **Bevy VBAO** | Bevy `ScreenSpaceAmbientOcclusion` | Implemented, validated Vulkan + DX12 | Smoother without temporal filtering; no WebGPU support in Bevy |
| **Off** | n/a | Implemented | A/B reference |
| **CACAO** | AMD FidelityFX CACAO (WGSL port) | Implemented; D3D12 smoke-tested on AMD, Intel, NVIDIA | MIT; adaptive horizon slices, depth/normal denoise, full/half resolution with joint-bilateral upsample; ambient-only bridge |
| **HBAO** | Horizon-based AO as published in 2008 (WGSL, written here) | Implemented; run on the RX 6850M XT (Vulkan, DX12), the RTX 3050 Ti and the Iris Xe (Vulkan) and the A18 Pro (Metal) | 8 directions of 4 steps by default, normal rebuilt from depth, depth-aware blur, full/half resolution with depth-aware upsample; ambient-only bridge; patent note in `docs/bistro.md` |
| **RTAO** | Hardware ray queries / Solari | Research only | Needs a different renderer path; not screen-space AO |
| **HBAO+** | NVIDIA GameWorks (binary library) | Approved 2026-12-06, not built | DX12 only; for the RTX 4090 workstation (remaining-work.md, "Platform work") |
| **ASSAO / XeGTAO** | Obsolete samples | Skip | Bevy VBAO already covers this ground |
| **VXAO / DFAO** | Voxel/distance fields | Out of scope | Requires extra scene data |
| **SSGI** | n/a | Not AO | Separate GI feature |

The renderer keeps exactly one AO technique active per camera. `AoTechnique` is
independent of the upscaler choice. CORTAO, CACAO and HBAO share the
ambient-only bridge; Bevy VBAO uses its own PBR path; Off removes the AO component.

## Upscalers / temporal filters

| Feature | Implementation | Status | Notes |
| --- | --- | --- | --- |
| **FSR 3.1 upscaling** | `bevy_upscalers` 0.1.0 / `sp-fidelity` | Vulkan validated; DX12 validated with static DXC on AMD/NVIDIA, and on Intel driver 32.0.101.7095 (2026-12-05; the earlier TDR gate is now opt-in) | WGSL, MIT, no AMD DLL |
| **FSR 3.1 frame generation** | `bevy_upscalers` | Available; x2. Validated 2026-12-05 on DX12 and Vulkan (RX 6850M XT, Iris Xe) and Metal (A18 Pro) | Same subgroup/DXC requirements as FSR upscaling. Needs the `wgpu-hal` command-pool patches (`patches/README.md`): without them AMD's DX12 driver and Intel's Vulkan driver run out of memory and lose the device within seconds |
| **DLSS Super Resolution** | `bevy_upscalers` + DLSS SDK **310.9.16** | Vulkan + DX12 validated on RTX 4090 | Runtime `nvngx_dlss.dll`; project UUID required |
| **DLSS Frame Generation** | Same | Vulkan + DX12 validated, x2 | Runtime `nvngx_dlssg.dll`; RTX 40+ |
| **DLSS Ray Reconstruction** | `bevy_upscalers` (NGX binding), as a Solari denoiser | Validated on an RTX 3050 Ti (Vulkan, slow) | Selected as a Solari denoiser (`dlss-rr`), not as a standalone upscaler; replaces the upscaler while it runs. Quality and cost on faster RTX GPUs are open. See [`solari-denoising.md`](solari-denoising.md) |
| **DLSS Multi Frame Generation** | Same NGX binding (`FG_MULTI_FRAME_COUNT` / `FG_MULTI_FRAME_INDEX`) | Wired; multipliers up to x4, x2 measured | `FrameGenSupport::max_multiplier(Dlss)` is 4; only x2 has been measured on the validation GPUs, x3 and x4 are untested |
| **FSR 4.1.2** | AMD FSR SDK 2.4 + `fsr-sdk` | Implemented DX12; validated on RX 6850M XT | Strict: runs only when AMD's runtime reports an FSR 4 provider, otherwise unavailable with the reason (no FSR 3.1.6 stand-in); Vulkan pending |
| **XeSS 3.0.2** | Intel XeSS SDK 3.0.2 | Implemented DX12 and Vulkan (Windows; Vulkan added 2026-12-05, fastest option on Iris Xe and RX 6850M XT). Y jitter and motion-vector scale fixed 2026-12-05 (earlier runs smeared). Intel Xe needs Intel's driver (>= 32.x) bound to the GPU: the ASUS 31.0.101.3962 returns `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`, and Windows Update reinstalls it over Intel's; `scripts/use_latest_intel_driver.ps1` binds Intel's | Native FFI; XMX on Arc, DP4a elsewhere; Vulkan needs the `wgpu-hal` patch in `patches/` |
| **FSR 1** | `bevy_upscalers` (`fsr1.wgsl`: small TAA, EASU, RCAS) | Implemented 2026-12-05; validated on Vulkan and DX12 (Iris Xe, RX 6850M XT) and Metal (A18 Pro); unit tests pass on Windows and Mac | WGSL, MIT, no vendor runtime; spatial with a TAA front end, history reset on cuts; sharpness 0..1; no frame generation. Fastest upscaler on every GPU tested on Vulkan and Metal; on DX12 it gains little (RX 6850M XT 3% below native) |
| **MetalFX** | `bevy_upscalers` (`metalfx.rs`, Apple's `MTLFXTemporalScaler` through `objc2-metal-fx`) | Implemented 2026-12-05; validated on Metal (A18 Pro); GPU unit tests pass | Temporal; part of macOS, nothing to ship; encoded into its own Metal command buffer in frame order; auto-exposure on (without it MetalFX clips at 2047); history reset on cuts; no frame generation. Auto picks it on Apple ahead of FSR 3.1 |
| **TAA** | Bevy `TemporalAntiAliasing` | Default anti-aliasing / AO denoiser | Removed while an upscaler is running; re-added when the upscaler is off or unavailable |
| **No upscaler** | Native resolution | Default | TAA on by default in the Bistro demo |

## Platform matrix

| Platform / backend | CORTAO | Bevy VBAO | Off | FSR 1 | FSR 3.1 | FSR FG | DLSS | DLSS FG | CACAO | FSR 4 | XeSS | MetalFX |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Windows Vulkan | Yes | Yes | Yes | Yes | Yes | Yes | Yes* | Yes* | pending | not wired (no Vulkan backend in `fsr-sdk`) | Yes | n/a |
| Windows DX12 | Yes | Yes | Yes | Yes | Yes with static DXC | Yes with DXC | Yes* | Yes* | pending | Yes (RDNA2+) | Yes | n/a |
| Linux Vulkan | Expected | Expected | Yes | Expected | Expected | Expected | Yes* | Yes* | planned | planned | planned | n/a |
| macOS Metal | Yes† | Yes† | Yes† | Yes† (faster than native) | Yes† (slower than native) | Yes† (6.5 FPS rendered: the GPU is too slow for it to help) | n/a | n/a | Yes† | n/a | n/a | Yes† |
| WebGPU | Unvalidated | Bevy says unsupported | Yes | Unvalidated | Unvalidated | Unvalidated | n/a | n/a | n/a | n/a | n/a | n/a |
| WebGL2 | No | No | Yes | No | No | No | n/a | n/a | n/a | n/a | n/a | n/a |

`†` Validated 2026-12-05 on an Apple A18 Pro (MacBook Neo, macOS 27.0.1):
the workspace tests pass (including the 14 GPU tests in `bevy_upscalers`
`tests/app.rs`), and the Bistro bench renders every AO technique and FSR 3.1
correctly. FSR 3.1 Quality costs more than it saves on that 5-core GPU (13.5
against 21.2 FPS native); FSR 1 Quality is faster than native (21.1 against
19.9 in a later run) and its unit tests pass on Metal; numbers in
[`perf-baseline-2026-12-05.md`](perf-baseline-2026-12-05.md).

`*` DLSS requires the NVIDIA runtime DLLs and a stable project UUID; on DX12 it
also requires `RenderPlugin::render_creation` to be set before device creation.
FSR on DX12 requires DXC; the `full` feature enables Bevy's statically-linked
DXC. FSR itself (the AMD SDK) supports DX12; the earlier "DX12 unsupported"
result was the FXC-only `bevy_upscalers` build, not an FSR limitation.

On 2026-12-04, Intel driver `32.0.101.7095` hung the GPU (`igfxn`, event
4101) about 11 s into CACAO + WGSL FSR 3.1 on DX12, while Bistro frames there
took 200+ ms (no texture mips, DX12 bindless off). `bevy_render_targets`
blocked FSR and DLSS on Intel DX12 with 32.x after that. On 2026-12-05, after
the mip and bindless fixes, the same driver ran FSR 3.1 alone, CACAO alone,
and CACAO + FSR 3.1 (30 s, then 60 s each at native and ultra-performance
on the full scene) with no GPU reset. The gate is now off by default. Set
`BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS=1` to turn it back on if the
hang returns; a blocked request renders native and reports the reason.

## Recommended defaults

AO and upscaling are orthogonal settings. There is no hidden "FSR implies AO X"
rule in the renderer. For a shipping profile, use these recommendations:

| Target | AO default | Upscaler default | Why |
| --- | --- | --- | --- |
| NVIDIA RTX, Windows | CORTAO (or VBAO on very large scenes) | DLSS Quality + optional FG | Best quality; CORTAO noise is temporally resolved by DLSS |
| AMD RDNA 2, Windows DX12 | CORTAO (or VBAO on very large scenes) | FSR 4 Quality | Validated on RX 6850M XT; pick FSR 3.1 explicitly on Vulkan |
| AMD RDNA 2/3/4, Windows DX12 | CORTAO (VBAO if you need a clean, cheap baseline) | FSR 4 Quality (FSR 3.1 on Vulkan) | FSR 4 through AMD's signed DLL; validated on RX 6850M XT |
| Intel Arc / iGPU, Windows | CORTAO (VBAO on low-end) | XeSS Quality on Vulkan (driver >= 32.x) | XeSS XMX on Arc, DP4a on Xe; on the Iris Xe 27.4 FPS against 23.1 native; see [`perf-baseline-2026-12-05.md`](perf-baseline-2026-12-05.md) |
| Apple Silicon | CORTAO (at half resolution it costs the A18 Pro 1% in the benchmark; it was 38% at full resolution) | MetalFX Performance (FSR 1 Quality for the most FPS) | On the A18 Pro MetalFX Performance gives 23.5 FPS against 21.1 native and rebuilds thin detail better than native; Quality breaks even (20.6). FSR 1 is a little faster but spatial; FSR 3.1 is slower than native |
| No upscaler | CORTAO | TAA | TAA is the denoiser; VBAO is the cheap, clean option |
| Debug / A-B | VBAO or Off | Off | Clean reference for comparison |

Bistro demo default profile: **CORTAO + TAA + no upscaler** (CORTAO since
2026-12-06; it was Bevy VBAO). Use the live settings
panel (top right) or press `O` for the other AO techniques and `U` for FSR/DLSS. The performance
HUD at the top left shows FPS and frame time with a graph.

## Options and required inputs

| Feature | Required camera/components | Controls |
| --- | --- | --- |
| CORTAO | `Cortao`, `DepthPrepass`, `NormalPrepass`, `Msaa::Off`, `Hdr` for tonemapping | radius, screen ratio, slope compensation, strength, filter sensitivities, seed |
| CACAO | `Cacao`, `DepthPrepass`, `NormalPrepass`, `Msaa::Off` | radius, strength, Low/Medium/High/Ultra quality, full/half resolution |
| HBAO | `Hbao`, `DepthPrepass`, `Msaa::Off` | radius, intensity, bias, Low/Medium/High/Ultra quality, full/half resolution |
| VBAO | `ScreenSpaceAmbientOcclusion`, `DepthPrepass`, `NormalPrepass`, `Msaa::Off` | quality (Low/Medium/High/Ultra), radius, thickness |
| FSR 3.1 | `Upscaling`, `DepthPrepass`, `MotionVectorPrepass`, `TemporalJitter`, `MipBias`, `Hdr` | Native/Quality/Balanced/Performance/Ultra; sharpness 0..1; history reset |
| MetalFX | Same as FSR 3.1 (`Upscaling` with the MetalFX technique), on Metal | Native/Quality/Balanced/Performance/Ultra (within the GPU's supported scale range); history reset; no sharpness; no frame generation |
| FSR 1 | Same as FSR 3.1 (`Upscaling` with the FSR 1 technique) | Native/Quality/Balanced/Performance/Ultra; sharpness 0..1 (RCAS); history reset (its TAA); no frame generation |
| DLSS | Same as FSR + NVIDIA runtime DLLs | Native/Quality/Balanced/Performance/Ultra; history reset; no sharpness |
| Frame generation | `FrameGeneration` on camera + `Upscaling` | x2 (FSR and DLSS here); `protect_ui` keeps the UI still (on by default; verified 2026-12-05 with FSR 3.1 on the RX 6850M XT) |
| TAA fallback | `TemporalAntiAliasing` + jitter/motion vectors | Removed automatically when an upscaler is enabled |
| Ambient-only AO | `ScreenSpaceAmbientOcclusion` bridge view | Replaces Bevy SSAO dispatch; PBR ambient uses CORTAO output |

## Vendor / licensing matrix

| Technology | Version used here | Distribution |
| --- | --- | --- |
| CORTAO | Reference algorithm; this WGSL port | MIT |
| Bevy | 0.20.1 | MIT OR Apache-2.0 |
| `bevy_upscalers` | 0.1.0 (local) | MIT |
| FSR 1 | EASU/RCAS ported to WGSL from AMD's `ffx_fsr1.h`, in `bevy_upscalers` | MIT; no AMD DLL |
| MetalFX | The system's MetalFX framework, through `objc2-metal-fx` 0.3 | Part of macOS; nothing to ship |
| FSR 3.1 | 3.1.4 via `bevy_upscalers`/`sp-fidelity` | MIT; no AMD DLL |
| DLSS | SDK 310.9.16 | Proprietary; ship runtime DLLs per NVIDIA license |
| Bistro | qian-o glTF/KTX2 conversion | CC BY 4.0 |
| San Giuseppe Bridge HDRI | Poly Haven | CC0 |
