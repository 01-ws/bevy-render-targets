# bevy-render-targets

**Ready-made, validated render targets for Bevy 0.20.** Add it to a project
right after Bevy. It gives every camera four ambient occlusion techniques,
temporal upscaling and frame generation through FSR, DLSS, XeSS and MetalFX,
and ray-traced lighting with Solari. Each target is a Cargo feature, selected
per camera at runtime, and reported with its reason when this GPU, driver or
API cannot run it. The vendor SDKs are wired in, so a project does not wire
each technique and SDK itself.

This repository also holds a **demo and benchmark** ([below](#the-demo-and-benchmark)).
It is a supplement, not part of what a project depends on: it shows every
target on scene packs, measures them, and is a way to validate them on your
own hardware before relying on them in your own project.

**Status: not released.** What stands between this and a release, and what is
known to be wrong, is in [docs/remaining-work.md](docs/remaining-work.md). The
terms these documents use are in [docs/glossary.md](docs/glossary.md).

## The render targets

### Ambient occlusion

| Technique | Implementation | Status |
| --- | --- | --- |
| [CORTAO](docs/cortao.md) | This workspace (`bevy_cortao`) | Validated on Vulkan and DX12. The default. |
| Bevy VBAO | Bevy `ScreenSpaceAmbientOcclusion` | Validated on Vulkan and DX12. |
| [CACAO](docs/cacao.md) | AMD FidelityFX CACAO, ported to WGSL | Implemented; smoke-tested on AMD, Intel and NVIDIA DX12. |
| [HBAO](docs/hbao.md) | Horizon-based AO as published in 2008, written here in WGSL | Implemented; run on AMD Vulkan and DX12, Intel and NVIDIA Vulkan, and Metal. |
| Off | n/a | A/B reference. |

One technique runs per camera. CORTAO, CACAO and HBAO write into Bevy's PBR
ambient path through an ambient-only bridge; Bevy VBAO keeps its own path.
HBAO+ (the NVIDIA library) is a planned DX12-only opt-in target, not built.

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

Status words: **Validated**, it has run on the hardware and backend recorded
for it; **Implemented**, the code is complete but has not run on that hardware
yet; **Planned**, decided, not built.

## Add it to your project

1. **Rust**, stable, 1.97.1 or later. On Windows the MSVC toolchain with Visual
   Studio's C++ workload; on macOS the Xcode command line tools.
2. **The dependency.** `bevy_render_targets` needs at least one feature. The
   default build has no vendor SDK dependency.

   ```toml
   [dependencies.bevy_render_targets]
   git = "https://github.com/01-ws/bevy-render-targets"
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

3. **The plugins and the camera component:**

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

4. **The vendor runtimes.** FSR 4, XeSS and DLSS need DLLs from AMD, Intel and
   NVIDIA. On Windows x64 the `fsr4` and `xess` features download the pinned
   runtimes into `target/vendor-runtimes/` at build time and check their
   SHA-256 ([docs/fsr4.md](docs/fsr4.md), [docs/xess.md](docs/xess.md)).
   `scripts\fetch_vendor_sdks.ps1` downloads them into `vendor/`, or you place
   them there by hand. DLSS is the only feature that links a vendor library at
   build time: `build.rs` downloads the pinned SDK and checks every file's
   SHA-256, or uses the checkout named by `DLSS_SDK`. It also enables Bevy's raw
   Vulkan init, which does not build on Apple platforms, so it is not in a
   default feature set.

To use only the upscalers, `bevy_upscalers` has its own
[README](crates/bevy_upscalers/README.md) and examples. For AO alone,
`cargo run -p bevy_cortao --example test_scene` orbits a set of objects with
pass views (`Final`, `AO`, `Bent`, `Scene`), sliders and orbit controls.

### What decides what a camera can use

| Layer | Decided by | When |
| --- | --- | --- |
| Compiled in | Cargo features (`upscaling`, `dxc`, `fsr4`, `xess`, `dlss`, `solari`, or `full`) | Build |
| Can run | The GPU, driver and API, reported through `RendererCapabilities` | Start, and while running |
| Offered | The application, through `RenderTargetPolicy` | Start, and while running |

A menu built on `RendererCapabilities::supports_ao`, `supports_upscaler` and
`supports_lighting`, and on `SolariDenoiserReasons::supports` for Solari's
denoisers, needs no code of its own to list only what the machine can run.

### Locking targets out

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

The same list can come from `BEVY_RENDER_TARGETS_LOCK=dlss,solari,framegen`,
from `RenderTargetPolicy::from_names("dlss, solari")`, or from the launcher's
manifest. The names: `cortao`, `vbao`, `cacao`, `hbao`, `fsr1`, `fsr3`, `fsr4`,
`dlss`, `xess`, `metalfx`, `solari`, `dlss-rr`, `svgf`, `metalfx-denoiser`,
`framegen`. "Off" and raster lighting cannot be locked. The policy is a
resource, so a game can change it while running. The environment variable adds
to the application's policy; it cannot unlock what the application locked.

### A player's settings are the game's

The crates keep no settings of their own and write nothing to disk. What a
camera runs is its `RenderFeatures`, a component the application spawns and
changes. Settings that a player chooses once and keeps are for the game to
build; nothing in these crates stands in the way:

```rust
// The player's choice, kept by the game, outlives the level's camera.
#[derive(Resource, Clone, Default)]
struct PlayerGraphics(RenderFeatures);

// Each level's camera starts from it.
commands.spawn((Camera3d::default(), player_graphics.0.clone()));
```

`RenderFeatures` derives `Clone` and `Reflect`, so a game can copy it from one
camera to the next, or write it out and read it back with Bevy's reflection
serializer.

### Bevy itself, unforked

The crates depend on the published `bevy = "0.20.1"` and add compute passes,
render systems and vendor SDK bridges through Bevy's public renderer API. They
build against unpatched Bevy. This workspace also carries local patches to
wgpu and Bevy in `patches/` ([patches/README.md](patches/README.md)): a
`[patch.crates-io]` applies only to the workspace that declares it, so a
project that wants those fixes copies them into its own. Without them it keeps
the costs [CHALLENGES.md](CHALLENGES.md) records, for example: upstream Bevy
0.20.1 turns bindless materials off on every DX12 device, so every material
gets its own bind group and batch; the patch sizes the slab by the device (64
on DX12, 2048 on Vulkan). CHALLENGES.md lists every fault and missing
capability met in Bevy, wgpu and the vendor SDKs, and how each is handled.

### Requirements

- **XeSS on Intel GPUs:** Intel graphics driver 32.0.101.7095 or later.
- **DLSS:** an RTX GPU with NVIDIA driver 596.49 or later.
- **FSR 4:** DX12, on a GPU that AMD's runtime gives its 4.x provider.
- **FSR 3.1 on DX12:** a build with the `dxc` feature.
- **Solari:** Vulkan or Metal, on a GPU with ray queries.
- **MetalFX:** macOS 13 or later; its denoiser, macOS 26.

### Validation

The current matrix was measured on an RTX 3050 Ti, an Intel Iris Xe and an AMD
RX 6850M XT on Windows (Vulkan and DX12), and on an Apple A18 Pro (Metal). The
RTX 4090 is the 4K reference machine for image-quality captures; its earlier
DLSS results are marked historical. Per-technology results and the reason for
every "unavailable" are recorded with the measurements.

| Backend | Status |
| --- | --- |
| Vulkan (Windows, Linux) | Validated |
| Direct3D 12 (Windows) | Validated |
| Metal (macOS, Apple Silicon) | Validated on an Apple A18 Pro |
| WebGPU | Implemented; not smoke-tested here |
| Direct3D 11 | Not supported: wgpu has no D3D11 backend |
| WebGL2 | Not supported: compute shaders are required |

## The crates

The render targets:

| Crate | What it does |
| --- | --- |
| [`bevy_render_targets`](crates/bevy_render_targets/README.md) | The one to add: AO, upscaler and lighting selection per camera, the ambient-only AO bridge, the vendor SDK wiring, and `RenderTargetPolicy`. |
| [`bevy_upscalers`](crates/bevy_upscalers/README.md) | Frame generation and upscaling: FSR 1, FSR 3.1, FSR 4, DLSS, XeSS and MetalFX. Used by `bevy_render_targets`; usable on its own. |
| [`bevy_cortao`](docs/cortao.md) | CORTAO ambient occlusion. Portable WGSL, no vendor code. Used by `bevy_render_targets`; usable on its own. |
| [`bevy_render_launcher`](crates/bevy_render_launcher/README.md) | The launcher that ships with a game: picks the GPU and graphics API. Reusable for any Bevy game. |

Optional crates in the same workspace, each usable on its own, for what a
scene is made of:

| Crate | What it does |
| --- | --- |
| [`bevy_render_packs`](crates/bevy_render_packs/README.md) | Scene packs: a scene as a folder with a manifest, found at run time, optionally signed and sealed ([docs/packs.md](docs/packs.md)). |
| [`bevy_render_weather`](crates/bevy_render_weather/README.md) | Weather: rain, wet surfaces, fog, cloud cover, the sun's and sky's light, wind and lightning from one state ([docs/weather.md](docs/weather.md)). |
| [`bevy_textures`](crates/bevy_textures/README.md) | How textures are laid over surfaces: any `StandardMaterial` without its repeat, at sizes that grow with distance, with a wander in brightness. |
| [`bevy_terrain2`](crates/bevy_terrain2/README.md) | Ground made while the game runs, or brought in from a heightmap and layer weights ([docs/terrain.md](docs/terrain.md)). |
| [`bevy_vegetation`](crates/bevy_vegetation/README.md) | Trees and grass grown while the game runs, at four levels of detail, swaying in the wind ([docs/vegetation.md](docs/vegetation.md)). |
| [`bevy_render_scatter`](crates/bevy_render_scatter/README.md) | Scatter: a few meshes placed many times (grass, trees, stones), with what to draw decided from each copy's size on screen ([docs/scatter.md](docs/scatter.md)). |
| [`bevy_water2`](crates/bevy_water2/README.md) | Water and other liquids: a sheet that lies level or carries a swell, eases over a shore, foams, floats things, takes rings and wakes, fills from a spring, mirrors the scene, and sixteen liquid presets from clear water to lava ([docs/water.md](docs/water.md)). |
| [`bevy_render_fire`](crates/bevy_render_fire/README.md) | Fire, from a candle to a bonfire: flames on cards, sparks and smoke as particles, a flickering light ([docs/fire.md](docs/fire.md)). |
| [`bevy_render_vfx`](crates/bevy_render_vfx/README.md) | Authored particle effects described engine-neutrally (`*.effect.json`), played with bevy_hanabi ([docs/vfx.md](docs/vfx.md)). |
| [`bevy_render_geometry_cache`](crates/bevy_render_geometry_cache/README.md) | Geometry caches: a mesh that is a different mesh every frame, such as a simulated flood ([docs/geometry-cache.md](docs/geometry-cache.md)). |

## Where the scenes come from

The demo's scenes are made with three tools of their own, each usable without
the others (private repositories of 01-ws for now, to be released):

| Tool | What |
| --- | --- |
| `unreal-to-blender` | An Unreal plugin that exports a level as it is, and the Blender add-on that imports it. |
| `blender-to-bevy` | A Blender add-on that exports a scene as a pack ([docs/packs.md](docs/packs.md)), with a scene tree meant for the Jackdaw editor ([docs/authoring.md](docs/authoring.md)). |
| `bevy-ship` | Packing, preparing, sealing and publishing game data: the `bevy-ship` command line (this workspace's `brt-pack`, moved out) and a Jackdaw extension. |

Our pipeline uses all three: an Unreal showcase level is exported, imported into
Blender, exported as a pack, and published with `bevy-ship`; the demo reads the
published catalog. `bevy_render_packs` and `brt-pack` stay in this workspace until
it depends on `bevy-ship`.

## The demo and benchmark

The `demo` crate ([docs/demo.md](docs/demo.md)) is exactly what it sounds
like: an application that shows every render target on scene packs, lets each
setting be changed live, and measures them. Use it to see what the targets do
and to validate them on your own hardware and drivers before relying on them in
your own project. It is not something a project depends on.

```powershell
play.cmd                                                 # the launcher, then the demo (Windows)
cargo run -p demo --release                              # the main menu, on any OS
cargo run -p demo --release -- --scene <pack id>         # straight into a pack
```

`play.cmd` runs `scripts/play.ps1`, which builds `demo` (with `dev-api,full`)
and the launcher, sets `BEVY_ASSET_ROOT` to the workspace root and starts the
launcher. Set `$env:WGPU_BACKEND = "dx12"` to use DX12.

**Scene packs.** The demo's scenes are the official scene packs. They are not
in the repository (they are too large): they are signed (sealed) packs installed into
`packs/<id>/` next to `assets/`, placed there by hand until they are hosted on
a CDN. `BRT_PACKS=<folder>` points at another folder ([docs/packs.md](docs/packs.md)).

**What it does.** It opens on a main menu with the chosen demo's picture, what
it shows, **Run demo** and **Benchmark**, and a strip of demo tiles (a
carousel and an **All demos** grid when there are more than seven). "System"
shows what this machine can run of the render targets, with the reason for
each one it cannot. In a scene, a menu bar (General, Scene, Graphics, Display,
Debug) has one row per setting, each listing only what this GPU and graphics
API can run, with sliders for the selected technique's parameters and a
performance overlay. Keys: `Esc` opens the Esc menu, `O` cycles AO, `U` the
upscaler, `Y` quality, `F` toggles frame generation, `1/2/3` select the pack's
cameras, `N` swaps day and night, `H` hides the menu bar, `F1` toggles the
performance overlay, `Alt+F` cycles Walk/Fly, `Alt+Enter` toggles borderless
fullscreen.

Nothing is kept from one run to the next, and each demo opens with its
camera's render targets at their defaults, so a benchmark run, a capture or a
comparison starts from a known state. That rule belongs to the demo, not to the
crates ([A player's settings](#a-players-settings-are-the-games)).

**The benchmark** runs with the settings as they are and shows the average and
1% low frame rate, measured for twenty seconds from where the scene is looked
at. `scripts\bench_matrix.ps1 -GpuTimings` measures every GPU, backend, AO
technique and upscaler, one fresh process per cell. Everything a person can do
in the demo, a program can do through its local [dev API](docs/dev-api.md),
without a window if need be.

**A package:** `cargo xtask dist` builds the `dist` profile (fat LTO,
stripped, every upscaler the platform can build; DLSS on Windows and Linux)
and writes `dist/brt-demo` (`dist/brt-demo.app` on macOS, signed ad hoc;
`--sign <identity>` signs it with a Developer ID):

| File | What it is |
| --- | --- |
| `launcher.exe` | What players start: pick the GPU and graphics API, then Play |
| `launcher.toml` | Which game it starts and which APIs it offers |
| `demo.exe` | The demo; also runs on its own, with Bevy picking the GPU |
| `*.dll` | FSR 4, XeSS and DLSS runtimes found in `vendor/` or `target/vendor-runtimes/`, plus the Visual C++ runtime |
| `assets/` | Textures, environment maps |
| `LICENSE`, `THIRD_PARTY_LICENSES.md`, `README.txt` | Licences and a short player readme |

`--no-build` packages what `target/dist` already has; `--clean` empties the
output folder first; `--zip` also writes `dist/brt-demo-<os>-<arch>.zip`, the
package as players download it.

The repository does not use Git LFS: a plain clone or GitHub's source archive
has every asset file. Commits up to `alpha-0.2.0` kept the environment maps in
LFS; a clone checked out there needs `git lfs pull`.

## Deep dives

The render targets, each with how it runs, its settings and its measured
results: [CORTAO](docs/cortao.md), [CACAO](docs/cacao.md),
[HBAO](docs/hbao.md), [FSR 1](docs/fsr1.md), [FSR 3.1](docs/fsr31.md),
[FSR 4](docs/fsr4.md), [DLSS](docs/dlss.md), [XeSS](docs/xess.md),
[MetalFX](docs/metalfx.md), [SVGF](docs/svgf.md), [upscalers](docs/upscalers.md),
[GPU memory](docs/gpu-memory.md).

The scene crates: [packs](docs/packs.md), [scatter](docs/scatter.md),
[terrain](docs/terrain.md), [vegetation](docs/vegetation.md),
[weather](docs/weather.md), [water](docs/water.md),
[fire](docs/fire.md), [effects](docs/vfx.md),
[geometry caches](docs/geometry-cache.md), [animated files](docs/animation.md).

The demo: [the demo](docs/demo.md) (builds, settings, keys, environment
variables), [the dev API](docs/dev-api.md).

The whole: [how the crates fit together](docs/foundation-and-benchmark.md),
[what a game renders and what covers it](docs/coverage.md), and
[what is left](docs/remaining-work.md).

## Licence

MIT, Copyright (c) 2026 ZERO ONE WORKS (01.ws, 01-ws). Third-party notices,
including the CORTAO reference implementation, are in
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). This project is not
accepting contributions at this time ([CONTRIBUTING.md](CONTRIBUTING.md)).
