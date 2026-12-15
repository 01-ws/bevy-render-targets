# Assets

Everything here but `packs/proving-ground/` is third-party material, adapted
for this project. None of that is covered by
the repository's MIT licence; each folder carries its own.

| Folder | What | Licence | Details |
| --- | --- | --- | --- |
| `packs/proving-ground/` | The Proving Ground, the test ground that ships (in the main menu with `--debug`): made by scripts in this repository (`scripts/range/make_range.py`, `scripts/gallery/make_gallery.py`, `scripts/liquids/make_liquids.py`) | MIT | `packs/proving-ground/pack.toml` |
| `environment_maps/` | San Giuseppe Bridge HDRI (Greg Zaal, Poly Haven), prefiltered cubemaps from DGriffin91/bevy_bistro_scene, unchanged | CC0 (the HDRI), Apache-2.0 (the prefiltered files) | [`environment_maps/ATTRIBUTION.md`](environment_maps/ATTRIBUTION.md), [`LICENSE-APACHE-2.0.txt`](LICENSE-APACHE-2.0.txt) |

The official scene packs are not in this repository: they are too large, and
each carries its own licence and attribution files. They are signed and are
installed into `packs/`, next to this folder ([`docs/packs.md`](../docs/packs.md)).

Under git the `.glb`, `.bin` and `.ktx2` files are Git LFS objects
(`.gitattributes` at the top of the project): run `git lfs install` before
adding or cloning them, or `git lfs pull` in a clone made without it.

`cargo xtask dist` copies this folder into the package as it is, notices
included.

Not included: the `pisa_*` environment maps that come with
`DGriffin91/bevy_bistro_scene` (made from the Pisa light probe of the USC ICT
gallery). The demo does not load them, and their source states no licence.
