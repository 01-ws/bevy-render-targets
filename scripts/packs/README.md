# Packs that are not hosted yet

One pack is not in this repository and is not hosted anywhere yet: the
Bistro. This folder holds its small files (manifest, title picture,
credits). The large files are made by a script from its publisher's
download.

The demo looks for an installed pack in `packs/<id>/`, which Git ignores
([docs/packs.md](../../docs/packs.md)). A pack that is not there is not
listed. The Proving Ground, the Classroom and Sponza need none of this.

| What | Where the demo expects it | Small files here | Large files made by |
| --- | --- | --- | --- |
| Bistro | `packs/bistro/` | `bistro/` | `scripts/fetch_bistro.ps1` |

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

## One file for a host

A pack folder becomes one file with a checksum for each file inside it:

```sh
cargo run -p bevy_render_packs --bin brt-pack -- make packs/bistro bistro.pak
brt-pack check bistro.pak
```

`bistro_demo --install bistro.pak` installs it. Once a file has a URL, a
`[[source]]` in the pack's manifest downloads it, as the Classroom and Sponza
do, and the manifest moves to `assets/packs/<id>/`.
