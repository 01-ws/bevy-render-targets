# Assets

Everything here is third-party material, adapted for this project. None of it
is covered by the repository's MIT licence; each folder carries its own.

| Folder | What | Licence | Details |
| --- | --- | --- | --- |
| `bistro/` | Amazon Lumberyard Bistro (ORCA), glTF 2.0 + KTX2, with our changes | CC BY 4.0 | [`bistro/ATTRIBUTION.md`](bistro/ATTRIBUTION.md), [`bistro/LICENSE.txt`](bistro/LICENSE.txt) |
| `bistro/BistroExteriorFakeGI.gltf` | Fill-light rig from DGriffin91/bevy_bistro_scene, unchanged | Apache-2.0 | [`LICENSE-APACHE-2.0.txt`](LICENSE-APACHE-2.0.txt) |
| `environment_maps/` | San Giuseppe Bridge HDRI (Greg Zaal, Poly Haven), prefiltered cubemaps from DGriffin91/bevy_bistro_scene, unchanged | CC0 (the HDRI), Apache-2.0 (the prefiltered files) | [`environment_maps/ATTRIBUTION.md`](environment_maps/ATTRIBUTION.md) |

Under git the `.bin` and `.ktx2` files are Git LFS objects (`.gitattributes`
at the top of the project): run `git lfs install` before adding or cloning
them, or `git lfs pull` in a clone made without it.

`cargo xtask dist` copies this folder into the package as it is, notices
included. The package carries `ATTRIBUTION.md` and `LICENSE.txt` with the
files; CC BY 4.0 requires both to travel with them.

Not included: the `pisa_*` environment maps that come with
`DGriffin91/bevy_bistro_scene` (made from the Pisa light probe of the USC ICT
gallery). The demo does not load them, and their source states no licence.
