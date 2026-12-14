# Assets

Everything here but `packs/proving-ground/`, the Harbour's scene and the
Forest's manifest is third-party material, adapted for this project. None of that is covered by
the repository's MIT licence; each folder carries its own.

| Folder | What | Licence | Details |
| --- | --- | --- | --- |
| `packs/proving-ground/` | The Proving Ground, the demo that ships: made by scripts in this repository (`scripts/range/make_range.py`, `scripts/gallery/make_gallery.py`) | MIT | `packs/proving-ground/pack.toml` |
| `packs/harbour/` | The Harbour, the water demo: made by a script in this repository (`scripts/harbour/make_harbour.py`), with five materials from ambientCG on its surfaces | MIT (the scene), CC0 1.0 (the materials) | [`packs/harbour/ATTRIBUTION.md`](packs/harbour/ATTRIBUTION.md) |
| `packs/forest/` | The Forest, the terrain and vegetation demo: a manifest the engine makes the whole scene from (ground, trees, grass, stones, water), and the textures `scripts/forest/make_forest.py` makes from ten ambientCG materials | MIT (the manifest), CC0 1.0 (the materials) | [`packs/forest/ATTRIBUTION.md`](packs/forest/ATTRIBUTION.md) |
| `packs/classroom/` | The Classroom (Christophe Seux's Blender demo): its manifest, picture and notices. Its one GLB (97 MB) is not here: the demo downloads it from its publisher | CC0 1.0 | [`packs/classroom/ATTRIBUTION.md`](packs/classroom/ATTRIBUTION.md), [`packs/classroom/LICENSE.txt`](packs/classroom/LICENSE.txt) |
| `environment_maps/` | San Giuseppe Bridge HDRI (Greg Zaal, Poly Haven), prefiltered cubemaps from DGriffin91/bevy_bistro_scene, unchanged | CC0 (the HDRI), Apache-2.0 (the prefiltered files) | [`environment_maps/ATTRIBUTION.md`](environment_maps/ATTRIBUTION.md), [`LICENSE-APACHE-2.0.txt`](LICENSE-APACHE-2.0.txt) |

The Bistro is a pack of its own, in a repository of its own
(`bevy-brt-demo-bistro`), with its own licence and attribution files
([`docs/packs.md`](../docs/packs.md)). An installed pack lives in `packs/`,
next to this folder, and is not part of this repository.

`packs/sponza/` here holds a manifest and the main menu's picture of the
demo, and nothing else. The manifest tells the demo where Intel publishes
the scene, and the demo downloads it from there when it is asked for. None
of Intel's files is in this repository.

Under git the `.glb`, `.bin` and `.ktx2` files are Git LFS objects
(`.gitattributes` at the top of the project): run `git lfs install` before
adding or cloning them, or `git lfs pull` in a clone made without it.

`cargo xtask dist` copies this folder into the package as it is, notices
included.

Not included: the `pisa_*` environment maps that come with
`DGriffin91/bevy_bistro_scene` (made from the Pisa light probe of the USC ICT
gallery). The demo does not load them, and their source states no licence.
