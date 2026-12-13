# Packs that are not hosted yet

Three sets of large files are not in this repository and are not hosted
anywhere yet: the Bistro, Jungle Ruins, and Sponza's flood. This folder holds
the small files of the two packs (manifest, title picture, credits). The
large files are made by scripts from their publishers' downloads.

The demo looks for an installed pack in `packs/<id>/`, which Git ignores
([docs/packs.md](../../docs/packs.md)). A pack that is not there is not
listed. The Proving Ground, the Classroom and Sponza need none of this.

| What | Where the demo expects it | Small files here | Large files made by |
| --- | --- | --- | --- |
| Bistro | `packs/bistro/` | `bistro/` | `scripts/fetch_bistro.ps1` |
| Jungle Ruins | `packs/jungle-ruins/` | `jungle-ruins/` | `scripts/jungle-ruins/` |
| Sponza's flood | `packs/sponza/flood/flood.geocache` | none | `scripts/convert_geometry_cache.py` |

The manifests here are the ones to edit. A copy in `packs/<id>/` is an
installed copy.

## Bistro

```powershell
scripts\fetch_bistro.ps1
```

The script clones the two upstream repositories, copies the scene into
`packs\bistro`, prepares the glTF files (`scripts\prepare_bistro.js`),
transcodes the textures (`crates\bistro_texprep`), and copies the small files
from `scripts\packs\bistro`. It needs git, Git LFS, node and cargo. The
result is about 2 GB.

The script wrote to `assets\bistro` until 13 December 2026. It has not been
run since it was pointed at `packs\bistro`.

## Jungle Ruins

The source is Intel's Jungle Ruins 1.0.1b, from the Intel Sample Library
(`jungle-ruins/credits_license.txt`). Each script's first lines give its
command. They were run by hand, in this order:

1. `extract_jungle.py`: takes the Blender library and the textures out of
   Intel's archive.
2. `jungle_scene.py` (inside Blender): `terrain.glb` and `ruins.glb`.
3. `jungle_dump.py` (inside Blender): every placed copy, as arrays.
4. `jungle_prototypes.py` (inside Blender): `protos/*.glb`, with their levels
   of detail.
5. `jungle_tables.py`: `scatter/*.scatter`.
6. `fix_glb.py`: puts right what Blender's exporter writes for the
   materials.

Put the results and the small files from `scripts/packs/jungle-ruins` into
`packs/jungle-ruins/`. The result is about 1 GB. No single command runs the
six steps, and they have not been run again from a clean download.

## Sponza's flood

The source is Intel's flood, a 5.5 GB Alembic cache.
[docs/geometry-cache.md](../../docs/geometry-cache.md) has the command and
the settings of the cut the pack plays (592 MB). The Sponza pack lists the
Flood layer as not installed while the file is missing.

## One file for a host

A pack folder becomes one file with a checksum for each file inside it:

```sh
cargo run -p bevy_render_packs --bin brt-pack -- make packs/bistro bistro.pak
brt-pack check bistro.pak
```

`bistro_demo --install bistro.pak` installs it. Once a file has a URL, a
`[[source]]` in the pack's manifest downloads it, as the Classroom and Sponza
do, and the manifest moves to `assets/packs/<id>/`.
