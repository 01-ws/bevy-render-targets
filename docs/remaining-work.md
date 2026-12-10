# Remaining work

Status: December 2026, Bevy 0.20.1 / wgpu 30. Validation hardware is listed in
[support_matrix.md](support_matrix.md); the RTX 4090 is the 4K reference machine,
and its earlier DLSS results are historical.
Each item below cites the document that holds its evidence.

## Release blockers

| Item | State |
| --- | --- |
| Licence texts of the Rust crates | `THIRD_PARTY_LICENSES.md` names the licences of about 620 crates; their texts are not collected into the package. `cargo-about` or similar. Needed before a public release. |
| DLSS licence gate | A public release that carries the DLSS runtimes needs NVIDIA's developer licence accepted and the application registered (`shipping.md`). |
| SVGF patent note | Open decision before a release (`solari-denoising.md`). |
| HBAO patent note | Open decision, US 8,878,849 B2 (`bistro.md`, "HBAO"). |
| macOS notarisation | The bundle is signed ad hoc. Notarisation needs a Developer ID identity; the process is documented in `shipping.md` and has not been run. |
| Hosting | Assets are 1.9 GB of Git LFS objects and must fit the host's LFS quota. `BistroExterior.bin` alone is 180 MB, over GitHub's 100 MB limit for a file outside LFS. |
| Hardware-recommended presets | Deferred on 2026-12-06. Requires a per-GPU default-benchmark table with one upscaler row per GPU. |

## Open defects and limits

| Area | State and evidence |
| --- | --- |
| Solari on the A18 Pro | Lights with the sun only: no lamp light, no bounced or sky light in shade, with any denoiser. Vulkan is correct. Present in every Mac picture since Solari first ran there (`solari-denoising.md`, "Per machine"). |
| Solari cost | With a denoiser, packaged build and the player's benchmark: 38.5 FPS on the RX 6850M XT (SVGF, FSR 3.1 Quality), 40.7 on the RTX 3050 Ti (DLSS RR Performance), 6.9 on the A18 Pro (SVGF and MetalFX Performance). `solari-denoising.md`, "What is left". |
| Street cubemap and frame pacing | Retaking the cubemap through the tour's dusk produces bursts of frames that take twice as long: 36 FPS against 64 on the RX 6850M XT, 7 against 15 on the A18 Pro, 6% off the average. Cheaper capture faces or fewer retakes are the options. |
| DX12 CPU recording | wgpu's DX12 backend records a frame in about three times the CPU time of Vulkan (8.0 against 2.6 ms on the RTX 3050 Ti). Without vsync DX12 is 18% behind on the RTX 3050 Ti and 8% behind on the Iris Xe; the RX 6850M XT absorbs it. Not investigated further. |
| Outdoor reflections | One cubemap taken on the square: correct in direction, approximate in position. Parallax correction or more probes along the streets would fix the position. |
| Water in glass | Not drawn: blended surfaces behind glass, Bevy issue 8742. Liquids do not refract; the meshes have no thickness. |
| Clouds | Sky only by default: no effect on the scene's light. Cloud shade (opt-in, off by default) dims the whole scene at once, with no shadow edge, and is not part of the sky light. Under a cloud, shadows get fainter rather than softer. |
| CORTAO debug views under an upscaler | `BISTRO_CORTAO_VIEW=ao` and `bent` cover only the top-left render-resolution part of the window while an upscaler runs; the rest shows the picture. Found 2026-12-07 on the RTX 4090 with FSR 3.1 Quality. The occlusion that reaches the lighting is not affected; only the debug composite is. |
| Winding against normals (asset) | 100,503 triangles of `BistroExterior.gltf` are wound against their own vertex normals, half of them on `Foliage_Leaves` (79,539 of 157,885), most of the rest on hedge cards, trunks and black metal. On the double-sided leaves Bevy then flips the normal of a card seen from its authored front. Rewinding them all at load made no measurable difference to the flicker of the Archway tree (temporal deviation 0.40 against 0.40 under TAA, 0.85 against 0.86 under FSR 3.1) and was not kept. The electrical boxes, which looked like the same defect, had rotated normals instead (fixed 2026-12-07, `assets/bistro/ATTRIBUTION.md`). |
| Material values (asset) | The scene's Specular maps are constants (`bistro.md`, "Material handling"); the demo gives each material a typical roughness and metalness for its kind (2026-12-07). The values each material had in the engine the scene was made in are lost. In testing: compared so far by eye at Le Paris Club, in the dining room and at dusk on the RTX 4090; not yet against the published renderings view by view. |
| Parallax and tessellation | The asset has no height or displacement maps (base colour, normal, specular and emissive only), and Bevy has no tessellation stage. Bevy's parallax mapping needs a depth map per material; none can be made from what the scene ships without inventing it. |
| Upscaler flicker on foliage | Most of what the upscalers showed was the street cubemap's hot spots (fixed 2026-12-07, `bistro.md`, "What the street reflects"). What remains is on the distant tree. Still, at 4K in the Archway view (RTX 4090), the mean temporal deviation is 0.29 for native TAA, 0.42 for DLSS, 0.44 for FSR 3.1, 0.81 for XeSS and 0.84 for FSR 1 (0.39, 0.61, 0.86, 1.35 and 1.85 before; 0-255 luminance). It sits on alpha-tested leaves. A less negative mip bias changed little. On the green door behind the tree: 0.23 TAA, 0.31 DLSS, 0.42 XeSS, 0.57 FSR 3.1, 0.66 FSR 1 (0.54, 0.76, 1.64, 1.54 and 2.49 before the cubemap fix), left on the thin bright edges of the jambs and the sill. |
| Foliage translucency | Off by default and not part of the benchmark or the reference scene. With it on (diffuse transmission 0.6 on leaves, plants and curtains), the leaves' brightness depends on the light behind them and does not hold steady across the AO techniques and lighting conditions, so it cannot be tuned against them. Needs its own tuning pass before it can return to the default scene. |
| Mirrors | No primary surface replacement for DLSS Ray Reconstruction or the MetalFX denoiser. |
| Upstream limits | No Solari on DX12 (wgpu lacks `BUFFER_BINDING_ARRAY` there). No leaf shadows under Solari (no alpha test for rays); `masked_block_rays` is the solid-card alternative. |
| Iris Xe DX12 | 21.1 FPS against 22.6 on Vulkan after the 2026-12-05 fixes. The difference is GPU time: opaque pass 19.4 ms on DX12 against 16.7 on Vulkan, prepass 6.6 against 5.8. Vulkan remains the launcher's default. |
| Discrete GPU presentation | Both discrete GPUs present to the panel through the Intel GPU; the RX 6850M XT waits about 8 ms per frame for the swapchain on Vulkan. |
| FSR 4 on RDNA 2 | 60 FPS against 70 native on the RX 6850M XT, provider 4.1.2. Expected on RDNA 2; XeSS or FSR 3.1 are the better choices there. |
| VBAO on AMD DX12 | The most expensive AO there: 62.2 FPS against 71.3 with no AO and 64.2 with CACAO. Bevy's SSAO takes 1.54 ms on DX12 and 1.05 ms on Vulkan; CACAO takes 0.91 ms. |
| Mac AO cost | CORTAO costs 38% of the frame rate on the A18 Pro, VBAO 25%, CACAO 27%; the Iris Xe loses 11 to 19%. |
| Per-pass GPU timings on Apple | Not available: Apple GPUs have no timestamp queries inside passes. `BISTRO_GPU_TIMINGS` adds nothing; `cpu_phases` shows acquire wait. |
| Pharmacy sign at distance | The mip fix is verified up close only; no view from across the square has been captured. |
| CORTAO hedge excess | At slope compensation 2, hedges stay 2 to 9% too dark. A depth-flatness variant brought them within 1% but lightened walls, doorways and trees by 2 to 4%; the total difference did not improve. The experiment is not in the tree. |
| DLSS multi frame generation | Wired through NGX's count and index parameters; multipliers up to x4 are allowed, only x2 has been measured. x3 and x4 are untested. |
| DLSS Ray Reconstruction | Runs on the RTX 3050 Ti (Vulkan, slow). Quality and cost on an RTX 4090 are not measured. |
| FSR 4 provider on Intel | On DX12 AMD's loader offers only the 3.1.6 provider for the FSR 4 name; the integration refuses it and FSR 4 is reported unavailable. |
| Intel driver rebind | Windows Update reinstalled the ASUS 31.0.101.3962 driver once; `-RemoveOlder` left Intel's 32.x best-ranked on 2026-12-05. XeSS reports `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER` if it returns. |
| Intel DX12 hang on 32.x | Did not reproduce on 2026-12-05 across FSR 3.1, CACAO, both together and the full scene. The compatibility gate is opt-in: `BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS=1`. The System log has `igfxn` 4101 entries to watch. |
| D3D12 debug layer | Graphics Tools was installed on 2026-12-05, so DX12 dev builds load the debug layer: 30 instead of 72 FPS on the RX 6850M XT. Release and `dist` builds are unaffected; `WGPU_VALIDATION=0` restores dev timings. |
| Bevy patch maintenance | `patches/bevy_render*` pin 0.20.1 and carry the bindless slab fix. Report upstream (slab size against the D3D12 sampler heap) and drop the patch when Bevy fixes it. `patches/bevy_pbr` pins 0.20.1 for the transmission depth read under a resolution override (2026-12-07); report upstream with the contact-shadow march, which has the same fault. |

## Verification gaps

These are known not to have been exercised, separate from the defects above.

- The test suite was not run on the Iris Xe after the last changes; it had
  passed there before them.
- `cargo test --workspace --no-run` compiled every test on 2026-12-06; the
  tests themselves were not executed. The protocol is in `CONTRIBUTING.md`,
  "Commands"; the GPU tests run serially with `WGPU_ADAPTER_NAME` set.
- `scripts/fetch_vendor_sdks.ps1` was tested end to end against local copies
  (download, extraction, both hash checks, a damaged file refused). The
  addresses and hashes were compared with the vendors' listings; nothing was
  downloaded from the vendors in that test.
- `scripts/fetch_bistro.ps1` was not run after it stopped copying the `pisa_*`
  maps and writing `ATTRIBUTION.md`.
- The Windows zip was not started after extraction. Its executable has the
  same hash as the benchmarked one.
- The duplicate-door, street-reflection, door-light and drinks fixes were
  inspected on the RX 6850M XT only; the other three GPUs ran the benchmark
  with them without errors.
- Only the dining room's second copy of the building was removed. No search for
  other duplicated pieces in the two scene files was made.
- After the last code change (translucency off under Solari), only the demo's
  tests and one benchmark on the RX 6850M XT were run again.
- One Mac run with `BISTRO_NO_PRACTICAL_LIGHTS=1` under Solari never finished
  loading and was stopped by the watchdog. Not investigated.
- The CORTAO measurement table in `docs/cortao.md` is from the morning runs
  (Terrace hedge 0.929 at slope 2). The evening runs gave 0.908 for that
  hedge; the table was not redone.
- The benchmark average fell from 95.7 to 83.7 FPS on the RX 6850M XT (Vulkan)
  over the day's fidelity work. Only the street cubemap's 6% share was
  measured on its own.
- The 0.1.0 package was built and hash-checked on 2026-12-06 (2.28 GB); the
  packaged executable was not started.

## Platform work

### RTX 4090: DLSS 5

Not started. State on 2026-12-06: DLSS here is Super Resolution, Frame
Generation and Ray Reconstruction from SDK 310.9.16 through the NGX binding in
`crates/bevy_upscalers/src/dlss/`. DLSS 5 (neural rendering) shipped in its
first game in autumn 2026 through Streamline; RTX 50 was the launch hardware
and RTX 40 support was announced. No public DLSS 5 SDK was found on 2026-12-06.
Whether the 4090's driver exposes it is unknown.

Checked again on 2026-12-09, from public sources only:

- DLSS 5 is not a newer DLSS Super Resolution. NVIDIA describes it as a
  neural rendering pass at the end of the frame ("3D-guided neural rendering",
  shown in games as "DLSS Neural Rendering") that adds lighting and material
  detail from colour, motion vectors and engine data (albedo, normals,
  lighting, masks), and that combines with SR, Frame Generation and Ray
  Reconstruction rather than replacing them. Launch hardware: RTX 50;
  launch title NBA 2K27 (driver 616.64 or newer, Streamline 2.14 or newer).
- The public DLSS SDK (<https://github.com/NVIDIA/DLSS>) is still at
  v310.9.16, the tag pinned here; it has no DLSS 5 feature.
- The public Streamline SDK is at 2.14.16. A developer-forum report says the
  2.14.1 package declares `kFeatureDLSS_NR = 1004` (`sl.dlss_nr`) but ships no
  plugin, header or integration guide for it; NVIDIA's developer pages offer a
  sign-up, not a download. Access appears to go through NVIDIA directly.
- So nothing in this repository can be upgraded to DLSS 5 today: the vendored
  SDK is the latest public one, and the feature is not in it.

Scope, once an SDK exists:

- A separate technique, `UpscalerTechnique::Dlss5` or its own switch if it
  replaces frame generation rather than upscaling. No substitution for DLSS 4.5
  in either direction.
- A separate cargo feature only if the binding differs. If DLSS 5 is an NGX
  feature, the existing binding gains a capability query, a create call and an
  evaluate call. If it is Streamline only, Streamline has to be brought in: it
  wraps the device and swapchain, so it needs manual hooking with the raw
  Vulkan and DX12 handles from `wgpu-hal`, where the frame-generation swapchain
  work already reaches them (`crates/bevy_upscalers/src/present`). That is the
  larger piece and needs sizing before it starts.
- Inputs are unknown until the SDK is read. The camera already produces colour,
  depth, motion vectors and jitter for DLSS SR, and the deferred G-buffer guides
  (albedo, normals, roughness) that Ray Reconstruction takes; anything further
  belongs in `crates/bevy_upscalers/src/inputs.rs`.
- Availability from the runtime, never from a GPU name. A new name in
  `RenderTarget::LOCKABLE` (`dlss5`) and a row in the menus where the runtime
  reports support.
- Acceptance: tests, package, default benchmark with it on and off, screenshots
  at the Bookshop and Courtyard cameras by day and night, and a row in the
  perf baseline matrix.

### RTX 4090: HBAO+

A DX12-only opt-in target; licence and notices are cleared. Nothing is built or
linked. The public HBAO algorithm is a separate target
(`AoTechnique::Hbao`, WGSL, every GPU and API).

Findings on 2026-12-06, from NVIDIA's repository and documentation, not from a
build:

- HBAO+ 4.0 (2018) is public at `NVIDIAGameWorks/HBAOPlus`, last changed in
  2021, under the "Nvidia Source Code License (1-Way Commercial)":
  redistribution under the same licence with its notices. No logo requirement
  and no patent grant were found.
- Direct3D 11 and Direct3D 12 only, feature level 11_0; no Vulkan, no Metal.
- A DLL with a C interface: `GFSDK_SSAO_D3D12.win64.dll`, header
  `GFSDK_SSAO.h`. On DX12, `GFSDK_SSAO_CreateContext_D3D12(device, node mask,
  descriptor heaps, &context)`; the caller reserves 60 CBV/SRV/UAV descriptors
  and 40 RTV descriptors. `context->RenderAO(queue, command list, input data,
  parameters, output, render mask)`; also `PreCreateRTs` and `Release`. Input is
  depth as a shader resource with the projection matrix, optionally view-space
  normals. Defaults: radius 1.0, bias 0.1, power exponent 2.0, 4 steps, blur
  radius 4, blur sharpness 16.
- No successor is named; for ray-traced pipelines NVIDIA's maintained route is
  the occlusion denoisers of NRD.

Scope:

- A hand-written FFI module for `GFSDK_SSAO.h`, in the manner of the NGX
  binding, behind a cargo feature of its own (`hbao_plus`), off by default,
  Windows DX12 only. The DLL loads at run time; without it the target is not
  listed.
- Device access: the raw `ID3D12Device`, queue and command list from
  `wgpu-hal`, where the DX12 upscalers and the frame-generation swapchain
  already reach them. HBAO+ gets its own descriptor heaps.
- Input and output: Bevy's depth prepass as the depth input. Bevy uses reverse
  Z with an infinite far plane; the header defines a hardware-depth mode with
  the projection matrix and a view-depth mode, so a conversion pass may be
  needed. The normal prepass is the optional normals. Output goes through the
  AO bridge (`crates/bevy_render_targets/src/ao.rs`).
- `AoTechnique::HbaoPlus`, labelled "HBAO+", listed where DX12 is the API and
  the DLL has created a context, on any vendor's GPU, with the runtime's answer
  as the reason otherwise. `BISTRO_AO=hbao_plus`; a lock name in
  `RenderTarget::LOCKABLE`; radius, bias, power exponent and blur as rows.
- Acceptance: tests, the package with the DLL, the default benchmark on DX12,
  pictures next to HBAO, CACAO and CORTAO, and a comparison with the ray-traced
  reference (only run on Vulkan; on DX12 it is two runs compared as pictures).

### BC-250: Linux

An AMD APU board (Zen 2 cores, RDNA 2 class GPU, 16 GB of GDDR6 shared between
CPU and GPU) run as a DIY Steam machine. It is the first Linux target and the
first unified-memory target apart from the Mac.

Unknown until the machine is available: distribution and Mesa version, whether
RADV exposes ray queries (Solari needs them), and how memory is split between
system and video memory (a firmware setting on these boards; the Bistro scene
takes about 3 GB of process memory on Windows).

Expected behaviour:

| Part | Expectation |
| --- | --- |
| Build | The default features compile on Linux; the Windows-only paths (XeSS, DLSS, FSR 4) are `cfg`-gated. `cargo xtask dist` builds the same binaries there; the vendor-DLL step is Windows only. Untested. |
| Graphics API | Vulkan only; the launcher should list Vulkan alone, as it lists Metal alone on the Mac. |
| CORTAO, VBAO, CACAO, clouds, FSR 1 | WGSL; expected to run. |
| FSR 3.1 | The WGSL passes used on the Mac are the path; the native FidelityFX build is Windows today. Which one the Linux build takes is unconfirmed. |
| FSR 4, XeSS | Windows-only runtimes (FSR 4: DX12; XeSS: DX12 and Vulkan); Intel and AMD ship none for Linux. Not listed. |
| DLSS | NVIDIA only; not listed. |
| Frame generation | Bound to the Windows swapchain work; expected unavailable, unconfirmed. |
| Solari | Runs if RADV exposes ray queries and the binding-array features on this GPU; otherwise no Lighting row. Watch memory with 16 GB shared. |
| Release | No scripts in a release, as on the other platforms. |

Acceptance: build and tests, a manual run of the demo to confirm the menus
list what is expected, the default benchmark, the package, then Solari and its
denoiser if ray queries are present. One row each in the perf baseline matrix
and `support_matrix.md`.

## Bevy 0.20 feature review

Requested 2026-12-06. Nothing here is started. The list covers everything
rendering-related in the [Bevy 0.20 release
notes](https://bevy.org/news/bevy-0-20/), including passing mentions.

| Feature | In the workspace today | Open question |
| --- | --- | --- |
| **Solari** | Done 2026-12-06: `RenderFeatures::lighting` and the demo's `L` key. Runs on the RX 6850M XT, RTX 3050 Ti and A18 Pro; not on DX12 or the Iris Xe. | Denoiser (done: SVGF, DLSS RR, MetalFX); point and spot lights once Bevy has them (PR 25913), then drop the raised lamp emission; alpha-tested rays for leaves; DX12 when wgpu has buffer arrays; quality knobs (`primary_di_samples`, `max_bounces`, world cache). |
| **Denoising for Solari** | SVGF, DLSS Ray Reconstruction and the MetalFX denoised scaler are implemented. | MetalFX Ray Reconstruction on the Mac; whether the DLSS SDK needs an update when `dlss_wgpu` moves. |
| **Mesh shaders** | Not used. | Whether a mesh-shader path (meshlets through meshoptimizer) is in scope; support on the three GPUs. |
| **WESL shaders** | CORTAO, the upscalers and the AO passes are plain `.wgsl`; the clouds are `.wesl`. | Whether to move the workspace's shaders to WESL (imports instead of copied structs). |
| **Texture compression** (`CompressedImageSaver`, `ctt`) | `bistro_texprep` prepares the Bistro textures. | Comparison with `bistro_texprep` (quality, size, load time, normal maps) and whether to replace it. |
| **Per-column change ticks**, **weak system ordering** | Not used by the workspace's own components and systems. | Whether the extract and prepare systems of `bevy_render_targets` and `bevy_upscalers` gain from either. |
| **Sprite materials**, **2D extended materials** | Not relevant to the 3D targets. | Whether anything in the launcher or the HUD depends on the old sprite path. |
| **Pan-orbit camera** | Static, Walk and Fly. | An orbit mode for inspecting AO up close. |
| **UI: elliptical BorderRadius, FixedNode, InlineBox** | Plain nodes. | Optional polish. |
| **HDR display output** | Not present; announced as next, not in 0.20. | Watch; the upscalers' HDR paths would need it. |

## Completed (record)

- **Shake and noise pass** (2026-12-07, RTX 4090, 4K): CORTAO's seed follows
  the frame counter (a clock-based seed changed every second frame at 120
  FPS); CORTAO and CACAO trace every pixel in the demo; FSR 1's anti-aliasing
  takes the camera jitter out; cloud shade and foliage translucency are off
  by default; under an upscaler, glass shows the room behind it again
  (`patches/bevy_pbr`), and so do frosted glass and contact shadows, which Bevy
  marched over the wrong part of the depth buffer (measured against TAA over
  27 views, inside and out, day, dusk and night); street reflections keep
  their world direction (Bevy bent them by the probe box's size, which
  magnified the door glass about tenfold); strict vsync by default (relaxed
  vsync tore on every frame over the refresh); materials get a roughness and
  metalness by kind;
  the street cubemap follows the view's resolution (2048 a face at 4K, the
  **Reflection resolution** slider, 256 before), and its filtered maps are
  read trilinear (the demo's default sampler was nearest, which gave the
  blocks in glass hard edges); the HUD shows the camera and sun in the form the
  `BISTRO_CAMERA_*` and `BISTRO_SUN_*` switches take; its texels are held under a ceiling, so the
  sun's reflections in it no longer come back as glints on every bumpy
  surface (the "metallic" street, and most of the flicker that went away with
  the sun's shadows); the electrical boxes' normals and tangents are rebuilt in
  `BistroExterior.bin` by `scripts/prepare_bistro.js` (under CORTAO the box
  by the bakery went from 0.76 of its brightness without AO to 0.88, against
  0.90 for VBAO and 0.93 for CACAO).
- **CORTAO** (2026-12-06): half-resolution tracing with a guided rebuild,
  `Cortao::strength`, one mip-chain texture, a sampling-spiral table, and a
  ray-traced AO reference in the demo (`BISTRO_AO_REFERENCE=1`). Accuracy and
  cost measured in `docs/cortao.md`; the demo uses slope compensation 2, and
  CORTAO is the default AO.
- **Solari** (2026-12-06): the `lighting` target, three denoisers, ReSTIR off by
  default, the `L` key and Lighting rows. `solari-denoising.md`.
- **Render target policy** (2026-12-06): `RenderTargetPolicy`,
  `BEVY_RENDER_TARGETS_LOCK`, the launcher's `[env]` table and the demo's
  `--lock`.
- **AO techniques**: CACAO port, HBAO port, the ambient-only bridge, the AO
  settings menus, and the reference pass that leaves are counted in.
- **Bistro fidelity pass** (two rounds, 2026-12-06): lamp glass, translucency,
  glass transmission, dining-room reflection probes, auto exposure, metalness,
  contact shadows, string lights, bloom, window glass, and the second copy of
  the building removed. Details and comparisons in `bistro.md`.
- **Scene and sky**: volumetric clouds that dim the sun, day/night swap, the
  street-reflections cubemap, the door-light probe, opaque liquids, and the
  sun/sky colour fix.
- **Upscalers**: XeSS on Vulkan, FSR 1 (WGSL TAA/EASU/RCAS), MetalFX temporal
  scaler, history reset on cuts, UI protection under frame generation, and no
  silent fallbacks.
- **DX12 fixes**: bindless material slab size (patched `bevy_render`),
  command-allocator exhaustion in frame generation (patched `wgpu-hal`),
  staging-buffer churn on the Iris Xe, and direct drawing of glass on Intel
  DX12.
- **Frame generation**: present-thread pacing, separate command submission,
  macOS surface and exit fixes, screenshots with frame generation on, and a
  device-loss panic fixed.
- **Tests and tooling**: the workspace test suite, the pipeline-cache settle
  helper, COM lifetime fix, `bench_matrix.ps1`, per-pass GPU timings,
  `cpu_phases`, the `trace` build, and in-engine benchmark screenshots.
- **Release**: `cargo xtask dist` with the `dist` profile, the reusable
  launcher, `game.log`, the player benchmark, macOS bundle and signing path,
  and 0.1.0 packages built for testing on 2026-12-06.
- **Apple Silicon**: release build, tests, all AO techniques, FSR 3.1 and the
  launcher validated on an A18 Pro (macOS 27.0.1).
- **Upscaler shortlist closed** (2026-12-05): XeSS Vulkan, FSR 1, MetalFX and
  history resets are in; Arm ASR, Snapdragon GSR, FSR 2.2, GTAO and XeGTAO are
  out of scope.

## Where the facts are

| For | Read |
| --- | --- |
| Targets and where they run | [`targets.md`](targets.md), [`support_matrix.md`](support_matrix.md) |
| Each technique | [`cortao.md`](cortao.md), [`cacao.md`](cacao.md), [`hbao.md`](hbao.md), [`fsr1.md`](fsr1.md), [`fsr31.md`](fsr31.md), [`dlss.md`](dlss.md), [`xess.md`](xess.md), [`fsr4.md`](fsr4.md), [`metalfx.md`](metalfx.md), [`svgf.md`](svgf.md) |
| The Bistro demo | [`bistro.md`](bistro.md) |
| Numbers | [`perf-baseline-2026-12-05.md`](perf-baseline-2026-12-05.md) |
| Solari denoisers | [`solari-denoising.md`](solari-denoising.md) |
| Packaging and licences | [`shipping.md`](shipping.md), `THIRD_PARTY_LICENSES.md` |

**When a target counts as implemented.** It has a real implementation, is
selectable in the settings menus, falls back in a defined way where it cannot
run, has run on the hardware it is for on the documented graphics APIs, has its
licence and runtime files in `THIRD_PARTY_LICENSES.md` and `shipping.md`, and
has the GPU, driver, API and date of the run in the perf baseline matrix.
Otherwise it is a candidate, blocked, or historical.
