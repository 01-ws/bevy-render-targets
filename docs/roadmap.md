# Renderer feature roadmap (AO + upscaling)

This is the proposed plan for turning the CORTAO crate into a vetted renderer
feature set for the game. It is deliberately phased: each phase has explicit
dependencies, test hardware, licensing gates, and exit criteria.

Status: **Phase 0-2 implemented and smoke-tested** on the previous RTX 4090
workspace (Vulkan + DX12). No vendor SDK is committed; the DLSS SDK is
downloaded into `target/` at build time when the `dlss` feature is enabled.
Phases 3-8 remain pending; Phase 4 (FSR 4) and Phase 5 (XeSS) now have native
DX12 implementations through the local `bevy_upscalers` fork. MetalFX and Vulkan
native paths still need the relevant hardware/runtime work.

> **Workspace handoff (December 2026):** the project is moving to an Intel Xe +
> AMD workspace. DLSS and MetalFX become historical results; FSR 4.1.2, XeSS,
> CACAO and XeGTAO become testable. The concrete checklist is
> [`remaining-work.md`](remaining-work.md).

## Validation results (2026-12-04)

Environment: RTX 4090, Windows 10, NVIDIA driver 580.88, Rust 1.100, Bevy
0.20.1, wgpu 30. Validation used
`cargo run -p bevy_render_targets --example renderer_lab` with the `upscaling`
and `dlss` features, on both `WGPU_BACKEND=vulkan` and `WGPU_BACKEND=dx12`.

| Feature | Vulkan | Direct3D 12 |
| --- | --- | --- |
| CORTAO ambient-only bridge | Works | Works |
| Bevy VBAO (`ScreenSpaceAmbientOcclusion`) | Works | Works |
| Off (no AO) | Works | Works |
| FSR 3.1 upscaling | Works | Works with static DXC |
| DLSS Super Resolution | Works | Works |
| DLSS Frame Generation | Works | Works |

Runtime AO switching (CORTAO -> GTAO -> Off -> CORTAO) was exercised through
the lab UI without validation errors on either backend. The ambient bridge was
confirmed by comparing contact pixels with open-floor pixels: contact regions
were roughly 40% darker, and disabling CORTAO removed that difference.

FSR 3.1 needs wgpu's `SUBGROUP` feature. On Vulkan it is exposed directly. On
DX12 wgpu can expose it only when the shader compiler is DXC; FXC cannot compile
subgroup shaders. The `full` feature enables Bevy's statically-linked DXC, and
with that FSR 3.1 is available and renders on DX12. A `dlss`-only build without
DXC falls back to off for FSR on DX12. The AMD FSR SDK itself supports DX12; the
earlier limitation was the FXC-only compiler path.
DLSS works on both backends when the `nvngx_dlss*.dll` runtime files are
discoverable. `cargo run` finds the auto-installed SDK under `target/`; a
directly launched executable needs `CARGO_MANIFEST_DIR` set to the workspace
root or the DLLs copied next to it. On DX12 the app must also set
`RenderPlugin::render_creation` to `bevy_upscalers::render_creation`.

Known cost of the ambient bridge: Bevy still creates the SSAO textures and bind
groups for the bridge view. The built-in SSAO dispatch is removed, so the GPU
work is saved, but the per-frame preparation remains. A future version can
replace the resource preparation with a dedicated bridge resource to remove it.

## Goals

1. Make AO a selectable renderer feature, not a single hard-coded technique.
2. Integrate upscalers behind capability checks, with broad-compatibility
   fallbacks.
3. Keep vendor SDKs out of the repository and behind optional features.
4. Validate on real hardware before porting to the game project.
5. Produce a settings model that can be serialized and shown in a menu, with
   only supported options exposed.

## Non-goals (for now)

- Shipping vendor SDK binaries in this repository.
- Replacing Bevy's renderer or writing a custom engine.
- Supporting WebGL2 (no compute shaders).
- Supporting D3D11 (wgpu has no D3D11 backend).
- Full GI/ray-tracing feature set; RTAO is a later research item.

## Architecture

Proposed workspace layout:

```text
CORTAO/                              # workspace root
  src/                               # bevy_cortao (AO algorithm + render nodes)
  crates/bevy_render_targets/         # AO selector + ambient bridge + upscaler
    examples/renderer_lab.rs         # AO/upscaler/settings lab
  crates/bistro_demo/                # primary Bistro scene, full feature bundle
  scripts/                           # Bistro asset prep
  examples/test_scene.rs             # CORTAO-only demo
  docs/
    bistro.md
    support_matrix.md
    upscalers.md
    roadmap.md
    shipping.md
```

Alternative: keep one crate and add Cargo features. The split is cleaner for
optional vendor dependencies and for a release build that only includes what the
game needs.

### Unified settings model

A `RenderFeatures` resource (or `RenderSettings`) drives the camera:

```rust
pub enum AoTechnique {
    Off,
    Cortao,
    BevyVbao,      // Bevy's built-in ScreenSpaceAmbientOcclusion
    Cacao,         // later: MIT CACAO port
}

pub enum UpscalerTechnique {
    Off,
    Taa,           // denoise fallback
    Fsr31,         // FSR 3.1.x
    Fsr4,          // FSR Upscaling 4.1.x, falls back internally
    Dlss,          // DLSS 4.x
    XeSs,          // XeSS 3.x
    MetalFx,       // spatial/temporal
}
```

Capability resources such as `FrameGenSupport`, `DlssSuperResolutionSupported`,
`bevy_metalfx::is_available()`, and custom FSR4/XeSS probes populate a
`RendererCapabilities` resource. The UI only shows supported options, and the
renderer falls back in a deterministic order:

```text
DLSS (NVIDIA) -> FSR 4 (AMD) -> FSR 3.1 (any) -> TAA -> Off
XeSS (Intel) is an opt-in alternative to FSR on Arc.
MetalFX is the macOS path.
```

### Render ordering

The production ordering must be:

```text
render at render resolution
  -> depth / normal / motion-vector prepass
  -> selected AO at render resolution
  -> apply AO to ambient/indirect lighting
  -> selected temporal upscaler
  -> post-process, UI, output
```

Only one AO technique and only one temporal upscaler may be active. TAA is a
fallback denoiser, not something to stack under DLSS/FSR/MetalFX.

The current CORTAO demo composite is a full-screen multiply in
`Core3dSystems::PostProcess`. It stays as a debug/lab path, but production AO
must be applied through the ambient path using
`CortaoViewResources::filtered_output` (or the selected technique's output).

## AO options

| Technique | Status | License | Fit |
| --- | --- | --- | --- |
| **CORTAO** | Implemented here | MIT | High-quality SSAO + bent normals; noisy without temporal filtering |
| **Bevy VBAO** (`ScreenSpaceAmbientOcclusion`) | Already in Bevy 0.20 | MIT/Apache-2.0 | XeGTAO-derived GTAO; applies AO to PBR ambient; requires MSAA off; no WebGPU |
| **CACAO** (AMD FidelityFX) | Not in Bevy; port needed | MIT | Adaptive/downsampled AO with 5 quality levels; DX12/Vulkan reference; good scalability |
| **XeGTAO** | Discontinued Intel sample | MIT | Reference for Bevy's SSAO; do not duplicate |
| **ASSAO** | Discontinued, superseded | MIT | Skip; CACAO/XeGTAO are better |
| **HBAO+** | Proprietary NVIDIA | Commercial | Skip unless licensed; no public source |
| **RTAO** | Research / hardware RT | n/a | Later high-end option; use Solari/ray query, not screen space |
| **VXAO / DFAO** | Requires voxel/distance-field data | Varies | Out of scope for the screen-space AO selector |
| **SSGI** | Not AO | Varies | Separate GI feature; out of scope |

Recommendation:

- Ship **CORTAO** and **Bevy VBAO** as the two AO tunables immediately.
- Add **CACAO** as the scalable/downsampled option; the WGSL port is now in
  place and needs the AMD/Intel performance comparison before it is recommended
  as a default.
- Do **not** add ASSAO/XeGTAO separately; Bevy's SSAO already covers GTAO.
- Keep **RTAO** as a later high-end experiment, not a release dependency.

## Phases

### Phase 0: Foundations (no vendor SDKs)

Scope:

- Create the workspace/meta-crate structure.
- Add `RenderFeatures`, `RendererCapabilities`, `AoTechnique`,
  `UpscalerTechnique`.
- Add capability-gated settings and deterministic fallback ordering.
- Refactor the test scene to use the unified settings.
- Add `docs/shipping.md` with SDK/license/DLL handling.

Validation:

- `cargo test`, `cargo clippy`, `cargo fmt`.
- Vulkan + DX12 smoke test.
- Settings tests: unsupported techniques are never selected.

Exit criteria:

- AO/upscaler enums and fallback logic are unit-tested.
- No vendor dependency is required for the default build.

### Phase 1: AO selector: CORTAO + Bevy VBAO + Off

Scope:

- Add Bevy's `ScreenSpaceAmbientOcclusionPlugin` and a selector that inserts or
  removes `ScreenSpaceAmbientOcclusion` based on `AoTechnique`.
- Keep CORTAO as the alternative technique.
- Expose tunables per technique:
  - CORTAO: radius, strength, screen ratio, slope compensation, filter.
  - GTAO: quality level, radius, thickness.
- Add an "AO only" / "A/B" debug view.
- Ensure only one AO technique is active.

Validation:

- Vulkan + DX12 on RTX 4090.
- Image/perf comparison CORTAO vs GTAO vs Off.
- Verify MSAA off and prepass requirements.
- Verify no double AO.

Exit criteria:

- Runtime switching without restart.
- No validation errors on either backend.
- Documented quality/perf tradeoffs.

### Phase 2: FSR 3.1 + DLSS (immediate, downloadable)

Scope:

- Add optional `upscaling` feature using `bevy_upscalers` 0.1.x.
- FSR 3.1 path builds with no vendor SDK.
- DLSS path behind a feature, using `auto-install` or `DLSS_SDK`.
- Add `Upscaling`/`FrameGeneration` components, `FrameGenSupport`-driven
  settings, and quality-mode UI.
- Add `MotionVectorPrepass`, remove TAA when an upscaler is active.
- Move AO application before the upscaler; disable the demo composite in this
  path.

Validation:

- FSR 3.1: Vulkan and DX12 on RTX 4090 (validated). DX12 needs static DXC, which
  `full` enables. An AMD/Intel GPU is still needed for vendor validation.
- DLSS: Vulkan + DX12 on RTX 4090 (validated; SDK download/license gate).
- Test camera cuts/history reset, alpha-tested foliage, thin geometry, UI.
- Compare native vs FSR vs DLSS at fixed camera and in motion.

Exit criteria:

- FSR and DLSS can be toggled at runtime; unsupported hardware falls back.
- AO is visible and stable before upscaling.
- No double temporal filtering.

### Phase 3: MetalFX (Apple Silicon)

Scope:

- Add macOS-only `bevy_metalfx` 0.5 feature.
- Spatial and Temporal modes; UI/HDR composition checks.
- Runtime availability check and graceful disable on non-macOS.

Validation:

- Requires an M-series Mac. If unavailable, mark as compile-gated and do not
  claim it validated.

Exit criteria:

- MetalFX spatial/temporal on macOS 13+.
- Performance and image-quality measurements on M-series hardware.

### Phase 4: AMD FSR Upscaling 4.1.2 (implemented on DX12)

Scope:

- Add `fsr4` feature using AMD FSR SDK 2.4.
- Ship only AMD's signed DLLs; do not redistribute the SDK.
- Implement FSR API integration through the DX12/Vulkan device.
- Let the loader fall back to FSR 3.1.6 on unsupported GPUs.
- Add capability detection and quality modes.

Validation:

- Requires RX 6000/7000/9000 hardware. Without it, block release validation.
- DX12 + Vulkan.
- Verify fallback on NVIDIA/Intel.

Exit criteria:

- FSR 4.1.2 on supported AMD GPUs; FSR 3.1.6 elsewhere.
- License/redistribution review complete.

### Phase 5: Intel XeSS 3.0.2 (implemented on DX12)

Scope:

- Add `xess` feature using Intel XeSS SDK 3.0.2.
- XeSS-SR DP4a fallback and XMX path on Arc.
- Optional XeSS-FG/XeLL later.
- Ship Intel runtime libraries per license.
- Integrate XeSS Inspector validation.

Validation:

- Requires Intel Arc hardware for XMX; test DP4a on NVIDIA/AMD too.
- DX12/Vulkan.

Exit criteria:

- XeSS-SR validated on Arc and DP4a fallback.
- If Arc hardware is unavailable, keep this phase behind an unshipped feature.

### Phase 6: CACAO / additional AO (implemented, validation pending)

Scope:

- Port AMD FidelityFX CACAO to WGSL or adapt its HLSL/GLSL to Bevy. **Done**
  in `bevy_render_targets/src/cacao.rs` + `shaders/cacao.wgsl`.
- Add quality levels, downsample/upsample, and adaptive sampling tunables.
  **Done**: Low/Medium/High/Ultra, full/half resolution, joint bilateral
  upsample.
- Compare CACAO vs CORTAO vs GTAO for quality and performance. **Pending**.

Validation:

- Vulkan + DX12; optional Metal via WGSL. **Pending AMD/Intel baseline.**
- Performance on low-end and high-end GPUs. **Pending.**
- Verify storage-texture/binding limits. **R16Float storage is gated by a
  runtime capability check.**

Exit criteria:

- CACAO is a selectable AO technique with documented tradeoffs.
- Only keep it if it beats GTAO/CORTAO on the target hardware.

### Phase 7: RTAO research (optional)

Scope:

- Evaluate ray-traced AO on top of Solari/ray-query hardware.
- Determine whether it is a separate AO technique or part of a future GI path.
- Not a release dependency.

### Phase 8: Production hardening

Scope:

- Integrate AO into the game's ambient lighting path.
- Settings serialization, capability UI, fallback policy.
- SDK/DLL packaging scripts and third-party license file.
- CI hardware matrix and performance budgets.
- Crash recovery / unsupported-GPU behavior.

## Test hardware matrix

| Target | Needed for |
| --- | --- |
| RTX 4090 (historical) | Vulkan + DX12 CORTAO, GTAO, FSR 3.1, DLSS |
| RTX 20/30 series | DLSS compatibility and older-RTX behavior (not in the new workspace) |
| AMD RX 6000/7000/9000 (new workspace) | FSR 4.1.2, FSR 3.1 fallback, CACAO, CORTAO |
| Intel Arc A/B (new workspace) | XeSS XMX, FSR 3.1, CACAO, XeGTAO |
| Intel Xe iGPU (new workspace) | XeSS DP4a, low-power AO/upscaler profiles |
| NVIDIA/AMD non-Arc | XeSS DP4a fallback (optional) |
| Apple M1–M5 | MetalFX spatial/temporal (not in the new workspace) |

If a hardware class is unavailable, the corresponding phase is **not**
release-validated. It can still be implemented behind a feature and documented
as unvalidated.

## Licensing and shipping gates

| Technology | Handling |
| --- | --- |
| FSR 3.1.6 | MIT; can vendor source/redistribute with notices |
| FSR 4.1.2 | Free SDK; ship signed AMD DLLs only; follow AMD terms |
| DLSS 4.5 | Free SDK; developer license acceptance; ship runtime DLLs; do not redistribute SDK |
| XeSS 3 | Free SDK; ship Intel runtime binaries per Intel license |
| MetalFX | Apple framework; macOS only |

Add `THIRD_PARTY_LICENSES.md` and a shipping script that copies only the
required runtime DLLs. Never commit SDK archives to the repo.

## Open approval questions

Phase 0-2 are implemented. Remaining decisions:

1. **Production AO target**: ambient-only integration is implemented and
   validated; keep or also expose the debug full-screen composite in game?
2. **Validation hardware**: which of AMD / Intel Arc / Apple Silicon can be
   tested? Which later phases should be implemented but marked unvalidated?
3. **Vendor SDK policy**: confirm shipping DLSS runtime DLLs and following the
   NVIDIA developer license, and whether FSR 4.1 / XeSS 3 native integrations
   are worth the custom renderer work.
4. **DLSS project id**: replace the placeholder `DLSS_PROJECT_ID` with the
   game's own stable UUID before shipping.
