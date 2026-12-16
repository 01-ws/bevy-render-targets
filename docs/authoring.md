# Authoring a scene: Jackdaw

Scenes are made anywhere glTF comes from (Unreal and Blender among them) and
brought in as packs ([`packs.md`](packs.md)); the conversion tools are not part
of this repository: `unreal-to-blender` (an Unreal plugin and a Blender importer),
`blender-to-bevy` (a Blender exporter writing packs) and `bevy-ship` (publishing,
with a Jackdaw extension), each in its own repository (README, "Where the scenes
come from"). The official tool for
editing and refining a scene, and for anyone making a scene of their own, is to be
**Jackdaw** (https://github.com/jbuehler23/jackdaw, MIT or Apache-2.0), a Bevy
scene and level editor. It is not a dependency of this repository: the bridge
lives beside it.

## Where it stands (evaluated 2026-12-14)

- Jackdaw 0.20.2 is on Bevy 0.20.1, this repository's: nothing to port.
- What worked: primitives, lights, a glTF placed in the scene (the Beach House's
  `scene.gltf`: 1,714 entities with their textures in about 20 seconds), moving
  things, saving and loading, a heightmap imported as Jackdaw terrain, and
  components of our own (stand-ins for water, fire and decals) shown in its
  inspector, saved and read back by the running game in Play.
- What did not, or not yet:
  - A glTF is placed as one node: what is moved inside it is not saved. The
    bridge has to place each asset as its own entity.
  - Terrain weights need Jackdaw material slots first; the terrain drew
    untextured.
  - Adding a component through `apply_bsn` dropped it silently (fixed upstream
    after 0.20.2); a vector written as text was saved invalid without a warning.
  - Primitives save their whole geometry (about 75 lines for a cube).
- Its scenes are `.bsn` (Bevy Scene Notation, text; `.bsb` binary). Components a
  project's game crate defines (`#[derive(Component, Reflect)]`) are found by
  themselves. Its extensions (`.jdext`) link Jackdaw's own Bevy, unpatched, so our
  renderer runs in its Play window (the project's game), not in its viewport.
- One maintainer, very active; it follows Bevy's main branch, so a project matches
  the editor's Bevy minor: we move with it or stay on its 0.20 line.

## The bridge (to build)

| Piece | What | Size |
| --- | --- | --- |
| `brt_pack_schema` | A data-only crate of components that are our manifest's tables: water, fire, effects, decals, scatter (pointing at the `.scatter` table), sun, view, layers, material extras. Shared by Jackdaw projects and our loader. Bevy's own lights, cameras and fog where they fit. | Small to medium |
| `brt-pack to-jackdaw` | A pack (or an open pak) into a Jackdaw project: the scene split into one glTF a unique asset, each placement an entity with its transform, each manifest table components, the terrain's layers made material slots and its heightmap and weights imported. Sealed official paks are never imported. | Medium |
| `brt-pack from-bsn` | A Jackdaw scene back into a pack: `pack.toml` from the components, `scene.gltf` composed of instanced nodes over the asset library, the terrain exported and converted; then `brt-pack make` or `seal`. | Medium to large |
| Gizmos | A Jackdaw extension drawing what has no mesh: the water's sheet, a decal's box, the sun's way, scatter points. | Medium |

The scene as Jackdaw authors it is the shipped scene: `scene.bsn` over a library of
unique assets, in the pack beside `pack.toml`, which keeps the tables that have no
component yet (terrain, scatter, water, decals). `blender-to-bevy` writes it
(`PACK_SCENE=jackdaw`); reading it here is the near-term update in
[roadmap.md](roadmap.md).

## What the Unreal export should be for this

- Collections: a library (one object a unique Unreal asset, at the origin),
  placements (linked duplicates only), markers, terrain, scatter (points only),
  and one collection a layer.
- Identity from custom properties (`ue_guid`, the asset's `/Game/...` path), never
  from generated names such as `_StaticMeshComponent0`.
- Markers as empties with `brt_kind` and the manifest's own keys as properties,
  passed on as glTF extras, so the importer is mechanical.
- glTF PBR first, extras on materials mirroring `[[material]]`; centimetres to
  metres and the handedness flip done once, in the Unreal exporter.

The evaluation's files are in an external evaluation checkout, not in this
repository.
