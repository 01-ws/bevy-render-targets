# Direction

`bevy-render-targets` is the rendering-target layer for Bevy: one integration
surface for ambient occlusion, temporal upscaling, frame generation and
ray-traced lighting. A project depends on one crate instead of assembling
each technique and each vendor SDK itself. The aim is the layer a Bevy project
can reach for when it wants these features to behave the same way across
Vulkan, DirectX 12 and Metal.

## Principles

- **Capability, not hardware names.** Every target asks the device, the driver
  and the vendor runtime whether it can run. A GPU name is never the test.
- **No silent substitutions.** A technique that cannot run keeps its selection,
  renders as if it were off, and reports the reason. FSR 4 is not replaced by
  FSR 3.1 under the same name, and one upscaler is not replaced by another.
- **Vendor SDKs are opt-in.** Cargo features decide what is compiled in. SDKs
  and runtime DLLs stay out of the repository. A feature that needs a vendor
  runtime may provision it when it is built (pinned versions, every file
  hash-checked, cached outside the repository). Turning the feature on is
  then the developer's decision to download it.
- **One selection model.** Compiled in, able to run, and offered to the player
  are three separate layers: Cargo features, `RendererCapabilities` and
  `RenderTargetPolicy`.
- **Validated on hardware.** A target is called implemented only when it
  renders and is selectable; validated only when it has run on the hardware and
  backend recorded for it.

## Scope

| Area | Targets |
| --- | --- |
| Ambient occlusion | CORTAO, Bevy VBAO, CACAO, HBAO, off |
| Upscaling and frame generation | FSR 1, FSR 3.1, FSR 4, DLSS, XeSS, MetalFX, TAA |
| Lighting | Bevy's raster path, Solari |
| Denoising | SVGF, DLSS Ray Reconstruction, MetalFX denoiser |
| Scenes (since 11 December) | Scene packs (official packs are signed and installed into `packs/`), layers, scatter, geometry caches, baked animation |
| Environment (since 11 December) | Weather, water |
| Validation | The demo, the packs in its main menu (installed into `packs/`), its launcher, its benchmark and its dev API |

AO, upscaling and lighting are selected per camera through `RenderFeatures`.
The application can withhold any target at run time through
`RenderTargetPolicy`, from code, an environment variable or the launcher
manifest.

## Near term

**Load Jackdaw-authored scenes (update required).** A shipped scene is authored in
Jackdaw ([authoring.md](authoring.md)) as the Jackdaw project's own content, and
bevy-ship packs it (since 2026-12-16): the pack holds the scene,
`scenes/<level>.bsn`, and every file it uses, as they sit under the project's
`assets/`: `models/<level>/<asset>.gltf` (one a unique asset),
`materials/<level>/<name>.material.bsn` (Jackdaw material assets, Bevy's
`StandardMaterial`) and `textures/<level>/` (Basis UASTC once prepared). Its
`pack.toml` has the id, name and version and one `[[file]]`, the scene; none of the
scene tables. This repository loads each `[[file]]` as a glTF
(`packs://<id>/<file>#Scene0`), so it does not draw such a pack yet. It needs:

- the `.bsn` read as the pack's scene (Jackdaw's runtime loader or Bevy's own scene
  reader), with its paths (`models/...`, `materials/...`, from the asset root)
  resolved inside the pack;
- `GltfSource` placements, and `MaterialOverrides` putting each glTF material name's
  material asset (`.material.bsn`) on the placed model's parts;
- Jackdaw's `Environment` (exposure, fog, sky, ambient) and Bevy's lights in the scene
  taken as the scene's view, effects, sun and lights, in place of the manifest's
  `[view]`, `[effects]`, `[sun]` and `[[light]]`;
- the terrain, scatter, water and decals, which reach a Jackdaw scene only as markers
  carrying their Unreal data (`Markers/<kind>`, `CustomProperties`), until each has a
  component in the scene.

**Compare with Jackdaw's render of the same scene.** Jackdaw draws a Jackdaw scene with
stock Bevy (glTF PBR, its `Environment`, no streaming): Dragon Graveyard, the first scene
built this way (2026-12-16), looked right there by default, with its lava, its lighting
and a smooth viewport. Before this repository reads `.bsn`, compare the two on one scene
to find what this one does differently or wrongly: emissive scaling (the lava),
exposure and light units (sun lux, lamp lumens, the EV100 the scene asks for), rect
lights (drawn as point lights in Jackdaw), shadow cascades and the shadow budget,
`[[material]]` extras (detail normals), texture formats and mips (Basis UASTC,
streaming), render layers, and frame time and GPU memory.

Until then `blender-to-bevy` writes a scene either way: into a Jackdaw project (the
default), or with `PACK_SCENE=gltf` into a pack folder with one baked `scene.gltf`,
what this repository reads today.

**Depend on bevy-ship.** `bevy_render_packs` and `brt-pack` are this repository's own
copy of the packing code that moved to bevy-ship, which has gone on since (packs made
from a Jackdaw scene, textures named by material assets prepared). Depend on bevy-ship
and drop the copy; rename the publisher's files and `BRT_*` variables with it.

## Status

[docs/targets.md](targets.md) lists every target with its state and evidence.
[docs/support_matrix.md](support_matrix.md) is the platform and feature matrix.
[docs/remaining-work.md](remaining-work.md) holds what is open.
[docs/foundation-and-benchmark.md](foundation-and-benchmark.md) is where the
workspace goes next: the crate layers, the integration contract and the
benchmark and fidelity suite.

## Non-goals

- Replacing Bevy's renderer or writing an engine.
- Shipping vendor SDK binaries in the repository.
- WebGL2, because the techniques need compute shaders.
- Direct3D 11, which wgpu does not support.
- A complete global-illumination or path-tracing feature set. Solari is
  integrated because it is Bevy's own lighting path; RTAO remains research.

## Design notes

- The workspace does not fork Bevy. It depends on the published crate and uses
  the public renderer API; small patches in `patches/` fix upstream behaviour
  that the validation scene depends on. Each is marked in the source and listed
  in CHALLENGES.md (section 1).
- The public surface is deliberately small: two plugins, one camera component,
  one policy resource, and the capability and reason resources a settings menu
  reads.
- What a scene needs around the targets is in crates of its own that depend
  on Bevy alone, not on the facade and not on each other: `bevy_render_packs`,
  `bevy_render_weather`, `bevy_water2`, `bevy_render_scatter`,
  `bevy_render_geometry_cache`. A game takes any one of them without the rest.
- Bevy's own first. A feature Bevy has is used as Bevy has it (its animation
  player, its instancing and GPU culling, its fog volumes); this workspace
  patches what is broken and writes only what does not exist.
- Nothing is cut for a GPU by hand. What a small GPU draws less of is decided
  by a rule in a library crate, with one named setting that every measurement
  reports ([scatter.md](scatter.md)).
- The demo exists to validate the targets, not as a game. Its controls and
  known limits are in [docs/demo.md](demo.md). Its demos are packs
  ([packs.md](packs.md)), and it is driven without a person through its dev
  API ([dev-api.md](dev-api.md)).
