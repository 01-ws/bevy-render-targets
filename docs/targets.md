# Render targets

`bevy-render-targets` is the umbrella for renderer targets and just-in-time
integrations. The rule is simple: a target is listed as **implemented** only
when it renders and is selectable in the demo; a target that needs porting or a
vendor runtime is marked **candidate** or **blocked**, not stubbed.

Status as of December 2026, Bevy 0.20.1 / wgpu 30. CACAO is implemented as a
WGSL target and smoke-tested on AMD, Intel and NVIDIA DX12. HBAO has run on all
four validation GPUs. The FSR 4 native DX12 path and the XeSS native DX12
and Vulkan paths are wired in `bevy_upscalers`. FSR 4 is refused where AMD's runtime offers only 3.1.6, as on
Intel; the RDNA 2 RX 6850M XT reported a 4.1.2 provider.

## AO targets

| Target | Source | Status | Notes |
| --- | --- | --- | --- |
| **CORTAO** | This workspace (`bevy_cortao`) | Implemented | Custom circular-occluder ray-traced AO; Vulkan + DX12 validated. |
| **Bevy VBAO** | Bevy `ScreenSpaceAmbientOcclusion` | Implemented | Bevy 0.15+ replaced GTAO with Visibility Bitmask AO. This is the built-in "SSAO" path. |
| **Off** | n/a | Implemented | A/B reference. |
| **GTAO** | three.js `GTAOShader` via `gtao-pass-wgpu` 0.1.1 (MIT) | Candidate | Raw wgpu render pass, not a Bevy plugin. Needs an adapter for Bevy's reverse-Z prepass depth and the ambient-only AO bridge. |
| **XeGTAO** | Intel XeGTAO (MIT) | Candidate | No Bevy 0.20 crate exists; requires a WGSL/render-graph port. |
| **CACAO** | AMD FidelityFX CACAO (MIT) | Implemented (WGSL port) | Adaptive horizon slices, depth/normal denoise, full or half resolution with joint-bilateral upsample. Selectable as `AoTechnique::Cacao`; uses the ambient bridge. Smoke-tested on AMD, Intel and NVIDIA DX12. |
| **HBAO** | Horizon-based AO as published (Bavoil, Sainz, Dimitrov 2008); written here, with NVIDIA's `nvpro-samples/gl_ssao` (Apache-2.0) as the public reference sample | Implemented (WGSL) | Selectable as `AoTechnique::Hbao`, `BISTRO_AO=hbao`, lock name `hbao`; uses the ambient bridge. 4 to 8 screen directions of 4 or 8 steps by quality preset (8 of 4 by default), normal rebuilt from depth, depth-aware blur in two passes, full or half resolution with a depth-aware upsample. Controls: radius, intensity, quality, resolution. 0.46 ms at half resolution and 0.88 ms at full on the RX 6850M XT (Vulkan, 1600x900, Bistro Courtyard camera), where CACAO at half resolution took 0.68 ms. Also run on DX12 (RX 6850M XT), on the RTX 3050 Ti and the Iris Xe (Vulkan) and on the A18 Pro (Metal). HBAO+ is a separate, planned target (row below). A patent note is in `docs/bistro.md` ("HBAO"). |
| **ASSAO** | Intel ASSAO (MIT) | Candidate | Older, superseded by XeGTAO; kept as an optional comparison target. |
| **RTAO** | Hardware ray queries / Bevy Solari | Candidate | Separate hardware-RT path, not screen-space. `bevy_solari` 0.20.1 provides ray-traced lighting/GI, not a drop-in AO component. |
| **HBAO+** | NVIDIA GameWorks | Not built | A binary library with DX11 and DX12 entry points (no Vulkan, no Metal), planned as a DX12-only opt-in; licence and notices are cleared. Plan: `remaining-work.md`, "Platform work". |
| **VXAO / DFAO** | Voxel/distance-field AO | Out of scope | Requires extra scene data. |
| **SSGI** | n/a | Not AO | Separate global-illumination feature. |

Superseded algorithms are intentionally first-class targets: they can win on
different scenes, resolutions, or hardware, and they are needed for A/B
validation.

### What is actually available on Bevy 0.20

- Bevy ships exactly one AO implementation: `ScreenSpaceAmbientOcclusion`,
  which is VBAO, not GTAO.
- There is no `bevy_ssao`, `bevy_cacao`, `bevy_xegtao`, or `bevy_hbao` crate on
  crates.io for Bevy 0.20; CACAO and HBAO are implemented in this workspace.
- `gtao-pass-wgpu` 0.1.1 is a raw wgpu GTAO pass (three.js port, MIT). It is
  the only external GTAO implementation found, and it still needs a Bevy
  adapter.
- `bevy_atmos` includes an SSAO setting but targets Bevy 0.19, so it is not a
  0.20 dependency.
- `bevy_solari` 0.20.1 is first-party ray-traced lighting/GI, not an SSAO
  component.

So "integrate the crate" is only possible for `gtao-pass-wgpu`; the other
classic AO options require ports into `bevy_render_targets`.

## Lighting targets

`RenderFeatures::lighting` selects what lights a camera's picture.

| Target | Source | Status | Notes |
| --- | --- | --- | --- |
| **Raster** | Bevy 0.20 PBR | Implemented | The default: shadow maps, clustered point and spot lights, light probes. |
| **Solari** | Bevy 0.20 `bevy_solari` 0.20.1 (MIT/Apache-2.0), `solari` feature of `bevy_render_targets` (in `full`) | Implemented | Raytraced direct and indirect lighting with ReSTIR. The crate switches the camera (`SolariLighting`, storage-capable main texture, no MSAA), makes opaque materials deferred only while a camera uses it, and gives every fitting mesh a `RaytracingMesh3d` after fixing its vertex layout (UVs, tangents, 32-bit indices). Runs on Vulkan (RX 6850M XT, RTX 3050 Ti) and Metal (A18 Pro); not on DX12 (wgpu has no arrays of buffers there) and not on the Iris Xe (no ray queries): `LightingReasons::solari` says why, and the camera stays rasterised. Denoisers are a selection of their own (`RenderFeatures::solari_denoiser`: SVGF, DLSS RR, MetalFX Denoiser; `solari-denoising.md`). No point or spot lights, opaque rays only; see `bistro.md`. |

## Sky / cloud targets

| Target | Source | Status | Notes |
| --- | --- | --- | --- |
| **Bevy Atmosphere** | Bevy 0.20 `Atmosphere` | Implemented | Built-in physical sky, sun disk, and atmosphere-driven IBL; no external crate. |
| **Sun/moon cycle** | This workspace | Implemented | 240-second day; sun and moon crossfade through twilight, and the moon is always the night light opposite the sun. |
| **Volumetric clouds** | This workspace (`crates/bistro_demo/src/clouds.rs`, `clouds.wesl`) | Implemented | A cloud layer marched in the transparent pass over Bevy's atmosphere, lit by the scene's sun and moon; see `bistro.md`. |
| **bevy-volumetric-clouds** | `bevy-volumetric-clouds` 0.2.0 (MIT) | Not used | Targets Bevy 0.18 only; needs a 0.20 port. Its own docs note that it does not integrate with Bevy atmosphere and only works from ground level. |
| **bevy_elements clouds** | `bevy_elements` 0.8.1 (MIT/Apache-2.0) | Not used | Targets Bevy 0.20 and includes volumetric clouds/day-night, but is a full environment system with its own camera, exposure, terrain and weather. Needs a scoped integration test. |
| **bevy_weather** | `bevy_weather` 0.2.0 | Blocked | Targets Bevy 0.19; not compatible with 0.20. |

The Bistro demo uses Bevy's built-in atmosphere, with its own clouds on top
(2026-12-06). Neither cloud crate was taken: `bevy-volumetric-clouds` needs a
render-graph port to Bevy 0.20 and replaces the sky instead of composing with
the atmosphere, and `bevy_elements` is a whole environment system. The demo's
clouds are one material on one mesh, so they need no render-graph code.

## Upscaler / temporal targets

| Target | Source | Status | Notes |
| --- | --- | --- | --- |
| **FSR 3.1** | `bevy_upscalers` / `sp-fidelity` | Implemented | Vulkan + DX12 (static DXC). |
| **FSR 3.1 Frame Generation** | `bevy_upscalers` | Implemented | x2. |
| **DLSS Super Resolution** | `bevy_upscalers` + DLSS SDK 310.9.16 | Implemented and validated | Vulkan and DX12, on RTX 4090 and RTX 3050 Ti. |
| **DLSS Frame Generation** | Same | Implemented | x2 measured; up to x4 wired. |
| **TAA** | Bevy | Implemented | Fallback denoiser when no upscaler is active. |
| **FSR 4.1.2** | AMD FSR SDK 2.4 + `fsr-sdk` | Implemented and validated (DX12) | Native signed-DLL path; validated on the RX 6850M XT (RDNA 2). Reported unavailable where AMD's runtime offers only a 3.1.6 provider, as on Intel; no stand-in is run under the FSR 4 name. Vulkan is not wired yet. |
| **XeSS 3.0.2** | Intel XeSS SDK 3.0.2 | Implemented and validated (DX12 and Vulkan on Windows) | Native `libxess.dll` FFI; XMX on Arc, DP4a elsewhere. Intel driver 32.x or later. |
| **MetalFX** | `bevy_upscalers` (`metalfx.rs`) | Implemented | Apple's temporal scaler; validated on an A18 Pro. |
| **DLSS Ray Reconstruction** | `bevy_upscalers` + NGX feature 13 | Implemented | Solari's denoiser on NVIDIA (`SolariDenoiser::DlssRayReconstruction`); run on the RTX 3050 Ti. |
| **MetalFX Denoiser** | `bevy_upscalers` (`metalfx.rs`, `MTLFXTemporalDenoisedScaler`) | Implemented 2026-12-06 | Solari's denoiser and upscaler on Apple, macOS 26 or later (`SolariDenoiser::MetalFxDenoiser`); run on the A18 Pro. |
| **SVGF** | `bevy_render_targets` (`solari_svgf.wgsl`) | Implemented | Solari's denoiser wherever Solari runs. `solari-denoising.md`. |
| **DLSS MFG** | `bevy_upscalers` | Implemented | Wired through NGX's count and index parameters; up to x4, x2 measured. |

## Integration policy

- Feature-gate vendor SDKs and crates; do not commit SDK binaries.
- Keep runtime capability checks and fallback behavior in
  `bevy_render_targets`.
- Add a target only with a real implementation and a demo-visible selector.
- Do not hold a target back because of the hardware it needs. A target that
  only some GPUs run is shipped, and asks the device and the vendor's runtime
  whether it can run here; nothing is decided from a GPU's name or a guess.
  Only a platform's real limits are fixed in code (macOS has Metal only).
- A selector lists what can run on the machine it is on and what the
  application has not locked (`RenderTargetPolicy`), as game settings do.
- A heavy feature that does not fit in the GPU's free memory is not offered,
  or refused with a reason, never switched on to fail (`GpuMemoryGate`,
  [`gpu-memory.md`](gpu-memory.md)). Solari is not offered on a discrete GPU
  with less than 5 GiB: a measured limit, not a guess from its name.
- Validate each target on the Bistro scene at the same camera and exposure.
- Record the target's licence and required runtime files in
  [`../THIRD_PARTY_LICENSES.md`](../THIRD_PARTY_LICENSES.md) and
  [`shipping.md`](shipping.md).
