# The render foundation and its benchmark suite

bevy-render-targets is meant to be the first crate a team adds after Bevy
when it starts a game. It gives the game render targets that are validated
on real hardware and that it can select: ambient occlusion, upscaling and
frame generation, ray-traced lighting and presentation. It also carries the
benchmark and visual-fidelity suite that shows they work. The suite is part
of this workspace today. Planned: the suite as the core of a separate
benchmarking project with more scenes than Bistro.

This document covers three things: the structure needed to get there, the
contract a game relies on, and how the suite measures. The principles are in
[roadmap.md](roadmap.md), defects and workarounds in
[CHALLENGES.md](../CHALLENGES.md), and open items in
[remaining-work.md](remaining-work.md).

## 1. Crate composition

For readers coming from Python, the mapping is:

| Python | Rust |
| --- | --- |
| package | crate |
| monorepo | workspace |
| pip extra | Cargo feature |
| `requirements.txt` with pins | `Cargo.lock` |

A game depends on one crate and switches techniques on with features.
Every other crate is something that crate is built from.

### Layers

Dependencies point downward only. A lower layer never knows about a higher
one.

| Layer | Crates (today -> intended) | Rule |
| --- | --- | --- |
| 5. Benchmark and fidelity | `bistro_demo`, `xtask` -> `bevy_render_bench` (scene-agnostic harness: capture plans, determinism, metrics, result schema) plus scene packages (`bench_scene_bistro`, more later) | Can depend on everything. Nothing depends on it. It can move to its own repository and use the layers below as published crates. |
| 4. Shipping | `bevy_render_launcher`, `xtask dist` | Used by a game's release, not by its renderer. |
| 3. Integration facade | `bevy_render_targets` | **The crate a game adds.** One plugin, one settings model (`RenderFeatures`), `RenderTargetPolicy`, and the capability and reason resources. Features select techniques. |
| 2. Vendor SDK and runtime | inside `bevy_upscalers` today: DLSS (NGX), FSR 4, XeSS, MetalFX bindings, plus runtime provisioning | Each vendor sits behind its own feature, isolated so that a game that turns it off compiles none of its code and fetches none of its files. |
| 1. Techniques | `bevy_cortao`; CACAO, HBAO, the VBAO bridge and TAA inside `bevy_render_targets`; FSR 1 and FSR 3.1 inside `bevy_upscalers` | Portable WGSL where possible, and each one usable on its own. |

Beside the layers, since 11 December, are the **scene-side crates**. Each
depends on Bevy alone: not on the facade, not on a technique, not on each
other. The demo is what puts them together.

| Crate | What a game gets from it | Note |
| --- | --- | --- |
| `bevy_render_packs` | A scene as a folder with a manifest: found at run time, downloaded from its publisher, checked, prepared once, reduced for a small GPU | [packs.md](packs.md) |
| `bevy_render_weather` | Rain, wet surfaces, mist, cloud cover, lightning, from one state | [weather.md](weather.md) |
| `bevy_water_features` | A surface that flows, foams, shows its bed and mirrors the scene | [water.md](water.md) |
| `bevy_render_scatter` | A forest's whole placement, and one rule for what of it is drawn | [scatter.md](scatter.md) |
| `bevy_render_geometry_cache` | A mesh that is another mesh every frame, played from a compact file | [geometry-cache.md](geometry-cache.md) |

The rule for them: usable alone, no knowledge of the demo, and Bevy's own
feature wherever Bevy has one (a pack's animation is Bevy's animation
player, [animation.md](animation.md), and has no crate here).

### Restructuring, in order

1. **Done (2026-12-09):** `bevy_cortao` moved from the repository root into
   `crates/`. The root is a workspace manifest only.
2. **Take the AO techniques out of the facade.** CACAO and HBAO live in
   `bevy_render_targets`. Move them into technique crates next to
   `bevy_cortao`: one crate per technique, or `bevy_ambient_occlusion` with a
   feature per technique. The facade then only selects and bridges, and a
   technique can be fixed and released without the whole stack.
3. **Split vendor bindings from portable upscalers.** `bevy_upscalers` holds
   FSR 1 and FSR 3.1 (portable WGSL) next to vendor FFI. Vendor bindings in
   crates of their own (in the style of `-sys` crates) keep their unsafe
   code, licences and runtime provisioning away from code that needs none.
4. **Extract the benchmark harness** from `bistro_demo` into
   `bevy_render_bench`. It holds the capture plan, determinism mode, frame
   statistics, screenshots, the result schema and the fidelity metrics now in
   `xtask`. `bistro_demo` becomes "Bistro scene + harness", and a new scene
   is a small crate.
5. **Version policy.** Move to each Bevy minor release in one step, all crates
   together. The local patches (CHALLENGES section 1) are a cost on every
   upgrade, so upstreaming them is part of the roadmap, not a side task.

### Features, the "extras"

- Every feature only adds, and none removes behaviour.
- A vendor feature may provision its pinned, hash-checked runtime when it is
  built. DLSS, FSR 4 and XeSS do, with `auto-install`. A
  game that leaves the feature off fetches nothing.
- Platform limits are compile-time configuration (cfgs), not run-time
  surprises:
  - XeSS and FSR 4 exist only on Windows;
  - MetalFX only on Apple;
  - Solari is offered on Apple again, at about 1.6 FPS fullscreen and
    19-20 FPS at 640x360-720x406. It is classified as a tech demo there.

## 2. The integration contract

What adopting the crate means, and what it promises:

1. Add `bevy_render_targets` with the features wanted, and its plugins.
2. Select techniques per camera through `RenderFeatures`. Withhold what a
   build must not offer with `RenderTargetPolicy`.
3. Ask why something is not running. Every target answers with a reason,
   in one of three kinds a game can tell apart:
   - **unsupported:** this GPU, API or platform cannot do it, for example
     DLSS on AMD or FSR 4 on Vulkan;
   - **not deployed:** it could run, but its runtime is missing on this
     machine. That is an installation error, and a test must count it as a
     failure;
   - **failed:** it was tried and broke (device error, out of memory). It
     needs fixing.

   Some of these are told apart only by message text today. Carrying the
   kind as data is part of the runtime-provisioning work.
4. Availability is per quality level, not only per technique. A menu must
   not offer a level the GPU refuses. The upscaler scale limits come from
   the device, for example MetalFX 1.0 to 3.0 on the A18 Pro.
5. Defaults follow what actually runs. When a requested component cannot
   run, settings that depend on it follow the component that does run. A
   Solari denoiser that cannot run still sets ReSTIR off today.
6. Ship with `bevy_render_launcher` (GPU and API picker) and `xtask dist`
   (which stages the vendor runtimes).

## 3. The benchmark and fidelity suite

### Running states

- **Capture plans** work like this:
  - one launch per GPU and graphics API;
  - in it, a list of states (camera, AO, upscaler and quality, lighting,
    denoiser, ReSTIR);
  - each state is applied through the same code paths as the game's
    menus, settled for N frames so temporal history converges, then
    captured (a screenshot and a frame-time window).
- Relaunching per state is slower and leaves live switching, which games
  rely on, untested.
- **Determinism:** fixed time of day, frozen clouds and animation, fixed
  exposure, no camera motion while capturing.
- **A fixed output resolution**, so screenshots from different GPUs line up
  pixel for pixel. Runs are fullscreen: windowed numbers differ, because
  composition and the present path differ.

### Measuring

- **Performance:**
  - mean FPS, 1% low, p50/p95/p99 frame time, and per-pass GPU time where
    available;
  - the 1% low matters more than the mean. Under camera motion it falls to
    about 45% of the mean on the BC-250, against about 85% for a static
    camera. Those hitches are a target in their own right.
- **Fidelity:**
  - a perceptual metric (NVIDIA FLIP), SSIM, PSNR, and mean and max colour
    difference (delta E), each against a reference;
  - for raster: the same GPU at native resolution with no upscaler;
  - for AO: the ray-traced AO reference (`BISTRO_AO_REFERENCE`);
  - for ray-traced lighting: a converged, high-sample render.
- **Expected deviation, the pass/fail bounds:**
  - the same GPU on another graphics API should be essentially identical;
  - another GPU vendor: small (precision and rasterisation rules);
  - an upscaler: within what its quality level implies;
  - AO: larger by nature, so it gets metrics plus a reviewer's judgement
    against the reference.

### Ray-traced lighting

Ray-traced lighting is classified per GPU from measurements:

- **playable:** at least 60 FPS, or at least 30 with frame generation;
- **borderline;**
- **tech demo:** under 15 FPS;
- **unsupported.**

Measured 2026-12-09, Bistro, Solari:

| GPU and API | Result | Class |
| --- | --- | --- |
| RX 6850M XT, Vulkan | 7 FPS without a denoiser, about 16 with one | borderline |
| RTX 3050 Ti, Vulkan | about 13-15 FPS; Ray Reconstruction runs out of memory at 1920x1200 on its 4 GB | borderline |
| BC-250, Vulkan | 1.3-3.6 FPS | tech demo |
| A18 Pro, Metal | 1.6 FPS fullscreen; 19-20 FPS at 640x360-720x406 with a denoiser | tech demo, offered at low resolution |
| Iris Xe | no ray queries | unsupported |
| any GPU on DX12 | wgpu's DX12 backend lacks arrays of buffers | unsupported |

### Results

- One JSON line per state, in a **versioned schema**.
- Every line carries an **environment fingerprint**: GPU, driver, OS,
  graphics API, build commit, features, runtime versions, output size and
  the plan's hash. Without it, a regression cannot be told from a driver
  update.
- **Baselines per machine**, with tolerances. A scheduled run compares
  against them and reports trends, not only failures.
- **Outcome taxonomy:** ok, unsupported, not deployed (a failure), failed,
  timeout. A matrix that passes only because something was unavailable has
  not tested it.

### Scenes

Bistro is the first scene, not the only one. Each new scene should cover
what Bistro does not:

- a simple scene that loads fast, for quick checks: the Classroom and
  Sponza (in, with six layers), both downloaded from their publishers;
- dense foliage, alpha, weather and effects: Jungle Ruins, Intel's sample
  scene (in; what it lacks is in [remaining-work.md](remaining-work.md));
- a synthetic AO and edge test scene with known answers (not built);
- an interior that is heavy on indirect light, for ray tracing (the
  Classroom is the interior there is; it has not been set up for this).

Those scenes stand still. What the upscalers and
frame generation are judged on is motion, and that has a scene of its own
since 12 December: the Range ([range.md](range.md)), which a script makes.
It is one of the two yards of the Proving Ground, the demo that comes with
the engine. A picture of it can be taken at a known
moment, so two upscalers are compared on the same one.

## 4. Recommendations

- **VRAM budgets per target.** Solari with Ray Reconstruction runs out of
  memory on a 4 GB GPU at 1920x1200, and then fails with a cascade of
  validation errors instead of a clean refusal. Query the adapter's memory,
  refuse or step down with a reason, and recover from device loss
  (CHALLENGES P11).
- **Pipeline warm-up and caching.** Hitches at camera cuts and lighting
  changes typically come from pipelines and shaders compiled on first use.
  A warm-up pass at load, plus wgpu's pipeline cache on Vulkan, are the
  first things to try.
- **Presentation is a target too.**
  - Present mode, frame pacing (the macOS timer fix, D12) and latency
    belong in the matrix.
  - Input-to-photon latency (NVIDIA Reflex, AMD Anti-Lag) is a later
    measurement.
- **Measure the automatic choice per GPU class.**
  - FSR 3.1 is slower than native on the A18 Pro (A9).
  - FSR 4 is slower than native on RDNA 2 (A3).
  - The facade's automatic upscaler choice should follow measurements, not
    assumptions.
- **Continuous integration.**
  - Compile every feature combination on Windows, Linux and macOS without
    a GPU.
  - GPU validation runs on real machines, at least one per vendor,
    including integrated GPUs, where most players are.

## 5. Findings of 2026-12-09

| Finding | Tracked in | State |
| --- | --- | --- |
| XeSS on Vulkan runs on Intel, AMD and NVIDIA, at quality and native | `docs/xess.md`, `scripts/validate_matrix.ps1` | validated |
| FSR 4 and XeSS runtimes not provisioned by the build, so a matrix passed without them | CHALLENGES A14, X7 | in progress |
| macOS timer coalescing made frame pacing late | CHALLENGES D12 | fixed |
| Fedora Atomic needs development headers layered | CHALLENGES D13 | documented |
| `WGPU_BACKEND=gl` panicked "Unable to find a GPU" | CHALLENGES B49 | refused cleanly; GL not supported |
| MetalFX Ultra Performance refused at almost every resolution (render size truncated, scale 3.0021) | `crates/bevy_upscalers/src/upscaling.rs` (`render_size`) | fixed |
| Solari with DLSS Ray Reconstruction runs out of memory on a 4 GB GPU | remaining-work.md | open |
| An unavailable Solari denoiser still changes the ReSTIR default | `crates/bevy_render_targets/src/denoiser.rs` (`default_restir`) | open |
| 1% low under motion is about 45% of the mean on the BC-250 | investigation | open |
| Solari on Apple at about 1 FPS fullscreen; 19-20 FPS at low resolution | section 1 | offered again as a tech demo |
| The project was branded CORTAO (window, variables, folders, root crate) | | fixed |
