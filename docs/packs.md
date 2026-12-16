# Scene packs

A **pack** is a demo's folder: a manifest, `pack.toml`, and the assets
the manifest names. The main menu shows whatever packs the demo finds; adding
a demo is adding a folder, and nothing in the demo's code names one.

The format and the code that finds and reads packs are the library crate
[`bevy_render_packs`](../crates/bevy_render_packs/README.md). The demo is one
consumer of it, and uses nothing a game could not. The publishing side (`brt-pack`) has
moved to its own repository as `bevy-ship`, which carries this format's
document too; the crate here stays until this workspace depends on it.

## Where packs are

Under the folder that holds `assets/` (the project root for `cargo run`, the
executable's folder in a package):

| Folder | What | Read as |
| --- | --- | --- |
| `assets/packs/<id>/` | Bundled: shipped with the demo, inside its own `assets/`. | `packs/<id>/<file>` |
| `packs/<id>/` | Installed afterwards. The official scene packs are here: signed (sealed) packs, several converted from Unreal showcase levels. They are not in the repository, being too large, and are placed here by hand until they are hosted on a CDN. A pack with a `[[source]]` is downloaded here. | `packs://<id>/<file>` |

`BRT_PACKS=<folder>` names another folder for the installed packs. A pack is
gigabytes, and a machine has more than one build on it (a developer's tree, a
package, the next package). With the variable they share one folder of packs,
and what one of them installed the others have. Without it each build has
its own `packs` and knows nothing of another's. A package built on a machine
whose tree has a downloadable pack installed offers to download it. It does
not list a pack whose manifest is not bundled at all. For a package that is
tried where it was built, `cargo xtask dist --link-packs` links the tree's
installed packs into it.

An installed pack replaces a bundled one of the same id. A folder whose
manifest does not read is reported at start and left out; the demo runs with
the rest.

Every official pack carries its own licence and attribution
files: nothing about a pack's licence is kept here.

## Installing a pack

A pack's repository is small: its manifest and its notices. The heavy files
do not travel with it. The manifest says where each comes from, a
`[[source]]` with a URL, a size and a SHA-256, and which files of that archive
the pack wants. Installing downloads them from their own publisher, as the
publisher publishes them, and nothing of them is hosted or passed on by this
project. (No official pack is downloadable yet: they are installed by hand,
see "Where packs are".)

A pack the demo has a manifest for but not the files of is **available**. It
is in the main menu with its download size, and asking for it installs it:

| How | What happens |
| --- | --- |
| The main menu's **Download** button | The pack is downloaded in the background, as published. The button shows the stage and the percentage. The demo stays in the main menu, and the pack is run when the person says. |
| `demo.scene` in the dev API | The pack is downloaded in the background while the scene that is up stays up. The demo changes to the pack when it is in. |
| `--scene <id>` | The pack is downloaded before the window opens, with its progress on the console: its first run. |
| `--install <id>` | The pack is downloaded, and the demo exits. For scripts and test machines. |

Installing is the same steps everywhere, and none is done by hand:

1. the archive is taken from the cache if it is there, else downloaded (with
   `curl`, which resumes a download that stopped and uses the system's proxy
   and certificates);
2. its size and SHA-256 are checked against the manifest. An archive its
   publisher has changed is refused, with both checksums, rather than used;
3. the files the manifest takes are unpacked into `packs/<id>/`, and the rest
   of the archive (other formats of the same scene, source files) is left;
4. the source is marked done in `packs/<id>/.fetch/`, so a second install
   does nothing.

A manifest cannot run anything: a source is data, and what is done with it
is the installer's fixed steps (`crates/bevy_render_packs/src/install.rs`).

Two settings keep machines that share a network from each downloading the
same gigabytes:

| Variable | Meaning |
| --- | --- |
| `BRT_PACK_CACHE` | A folder of archives named by their SHA-256. One found there is used without a download; one downloaded is left there. |
| `BRT_PACK_MIRROR` | A base URL that serves archives by their SHA-256 (`<mirror>/<sha256>`). Tried before the source. |

## A pack as one file

A pack is a folder, and a folder is awkward to pass on: nothing says all of
it arrived, or that it is what was sent. `<id>.pak` is the folder in one file
that says both (`bevy_render_packs::pak`).

It is a ZIP, so anything opens it. In it, in this order: `pack.toml`, so that
what the pack is can be read without reading the pack; `checksums.toml`; then
the files, under the paths they have in the folder. `checksums.toml` has the
pack's id and version, the SHA-256 of every file, and one hash over all of
those, which is the pack's. What is compressed already (textures, pictures, geometry
caches) is stored as it is and the rest is deflated. The same folder makes
the same file, byte for byte. What starts with a dot in the folder (a
download's staging, a repository's own folder) is not the pack's and is left
out.

```
cargo run -p bevy_render_packs --features publish --bin brt-pack -- make packs/<id> <id>.pak
brt-pack list <id>.pak              # what it says of itself
brt-pack check <id>.pak             # read all of it, every file against its checksum
brt-pack unpack <id>.pak <packs>    # install it: <packs>/<id>
```

A pak becomes a pack in three ways: `brt-pack unpack`; the demo's
`--install <file.pak>`; or by lying in the folder of installed packs, where
the demo unpacks it at its next start. Each time every file is held against
its checksum as it is written, into a folder beside the pack's own. Only
when all of it is there and right does it take the pack's place: what was
installed before is still there if anything fails. A pak with a file its
checksums do not name is refused. A pack's folder that is a link is not
replaced. A pack that is this very pak already is left as it is.

| Pack (both since removed) | Files | As a folder | As a pak |
| --- | --- | --- | --- |
| A large dense street scene | 570 | 1,975 MB | 1,845 MB |
| A palace atrium, with every layer | 177 | 4,985 MB | 4,247 MB |

(RTX 4090 machine, one core.) What it is not yet: read in place. A pak is
unpacked to be used, so an installed pack takes its size twice while the pak
is kept. Mounting one as the asset source, and a compression that does
better than deflate on scene buffers, are the next steps.

## Sealed packs: official packs, protected

A pak is a ZIP anyone can open, which is what a community pack wants:
people build them, pass them on and look inside. A publisher's own packs
(the official demos, its artists' work) are **sealed** instead
(`bevy_render_packs::sealed`, format 3):

- **every file is encrypted** (ChaCha20-Poly1305) under a key of its own,
  after it is compressed (zstd, level 19 from `brt-pack`) where that pays;
  the game reads it in pure Rust (ruzstd), so only the publisher's build
  (feature `publish`) has libzstd; the files' names, keys,
  sizes and SHA-256s are in an index encrypted under the pack's key, a new
  one every time the pack is sealed. A file is checked against its SHA-256
  as it is read. Two files with the same content are stored once;
- **the pack's key is wrapped** with a generation of the publisher's
  distribution key. Builds carry the last few generations, built in (each
  masked) from the publisher's configuration when they are built, never in
  the source; a debug build also takes one from `BRT_SEAL_KEY`. A build
  without the key lists the pack and says why ("an official pack: it opens
  in the publisher's build");
- **the manifest, the seal and the index are signed** (Ed25519). A pack is
  official when its signer is one of `sealed::OFFICIAL_SIGNERS`;
  `BRT_TRUSTED_SIGNERS` (public keys in hex, separated by commas) adds
  signers a machine trusts. A changed byte fails the signature or the file;
- **it is read where it lies**: a sealed `<id>.pak` in the folder of
  installed packs is opened when the application starts and its files are
  served to `packs://<id>/...` out of the file, decrypted in memory. Nothing
  is unpacked to disk. The manifest stays in the clear, for the menus;
- **it is sealed again cheaply**: a file keeps its key and ciphertext while
  its content is the same, so sealing a pack again copies every file that did
  not change from the last seal as it is, without reading it back. Only what
  changed is compressed and encrypted, and an update carries only that.

What it is not: secret from someone who takes the distribution key out of
a build, or the pictures out of the GPU. It keeps a downloaded pack from
being unzipped and its files reused, and it says whose a pack is. A sealed
pack cannot hold a geometry cache's sequence, which is streamed from disk.

### The publisher

One file holds a publisher's identity: `brt-publisher.toml` at the
workspace's root (or `BRT_PUBLISHER_CONFIG`), which git ignores
(`bevy_render_packs::publisher`). Its one secret derives everything else:
the signing key, and generation `g` of the distribution key
(`<name>-g<g>`). With rotation on (the default) the generation moves on every
`days` (90) from `start`; builds carry the last `keep` (4) generations and the
next one, and a pack sealed under the oldest of them is sealed again at the
next publication (only its key is wrapped anew; its files are copied).

```toml
[identity]
name = "official"
secret = "<64 hex digits>"      # never committed; keep a copy somewhere safe

[rotation]
enabled = true
start = "2026-12-15"
days = 90
keep = 4

[publish]
packs = "packs"                 # the pack folders that are published
out = "dist/cdn"                # what goes on the CDN
base_url = "https://cdn.example.com/brt"   # where the catalog is served; file:// for a folder
github = "01-ws"                # optional: released on GitHub instead (below)
repo = "bevy-render-targets-demos"
```

```
brt-pack init [<name>]                         the configuration, with a new secret; prints the public key
brt-pack publish [<id> ...]                    seal what changed, make updates, sign the releases
brt-pack publish --prepare-only [<id> ...]     prepare the packs into the publication (the slow part), seal nothing
brt-pack --threads <n|all> publish ...         the encoder and the compressor on more cores (a quarter by default)
brt-pack seal <pack folder> <out.pak> [--previous <old.pak>]
brt-pack unseal <file.pak> <folder>            a sealed pack as a folder again, to change it
brt-pack diff <old.pak> <new.pak> <out.brtpatch>
brt-pack apply <old.pak> <update.brtpatch> [<out.pak>]
brt-pack list <file.pak>                       what it says of itself and who signed it
brt-pack check <file.pak>                      open it and read every file
brt-pack catalog <catalog-v2.json>             what a catalog and its demos' releases list, and whether they hold
brt-pack keyring <out.toml>                    what a build needs to open the packs, without the secret
```

A machine that builds the application but does not publish (another OS, a
build server) gets `brt-keyring.toml` (from `brt-pack keyring`) instead of
the configuration: the generations of the distribution key a build carries,
the signer's public key and the catalog's address, which every official build
holds anyway. The build script reads it beside the workspace's root, or where
`BRT_KEYRING` names. Git ignores it too; move it as you would a password, and
make a new one when the key rotates.

### Publishing, the catalog and updates

`brt-pack publish` goes through the pack folders. A pack that did not change
(its manifest and every file's SHA-256, remembered by size and time so
unchanged files are not read) keeps its publication. One that changed is
sealed again from its last release, with the next version written into
its manifest when its own version did not move on, and an **update** from
the version before: the new pack as runs of bytes the old one has and the
bytes it does not (`bevy_render_packs::patch`). Applying an update needs no
key; it copies runs and checks the result's SHA-256 before it replaces the
installed pack.

Two signed files say what there is (`bevy_render_packs::catalog`):

- the **catalog**, `catalog-v2.json`: a global record of the publisher's
  demos, each with its name and where its releases are. It is signed again
  only when a demo is added or renamed;
- each demo's **releases**, `releases-v1.json` beside its manifest: every
  version still released, what each needs of the build that opens it
  (`sealed-3`, `index-image-sizes`, `basis-uastc`), its sealed file, size,
  SHA-256, menu entry and updates. Releasing a demo writes this file and
  nothing else, so demos are released one at a time.

A build fetches the catalog, then each demo's releases, and takes the latest
release it opens (`catalog::choose`, against `catalog::READS`): a build
that predates prepared textures keeps the version it can open. Both files
count up, so an older one is not taken for a newer one. Each file's name
carries its format, so a later format is a new file older builds never meet.

```
dist/cdn/catalog-v2.json
dist/cdn/packs/<id>/releases-v1.json
dist/cdn/packs/<id>/<version>/<id>.pak, <id>-<from>-<to>.brtpatch, pack.toml, card.jpg, picture.jpg
```

That folder can be served as it is from a CDN. Or, with `github` set, the
packs are released on GitHub, in one public repository (`repo`): each pack's
manifest and pictures in its folder `<id>/`, tagged `<id>-v<version>`; its
sealed file and its update as the assets of that tag's release (GitHub takes
files up to 2 GB there, with no limit on a release's total); and
`catalog-v2.json` and each demo's `<id>/releases-v1.json`, which `base_url` points at
(`https://raw.githubusercontent.com/<github>/<repo>/main`). The catalog names
the release and raw addresses, and a player's machine needs no git: the
demo downloads over https as before. `scripts/release_packs.ps1 -Org <github>`
creates the repository if need be, pushes the folders and tags, creates the
releases that are missing, and pushes each demo's releases and the catalog last, once everything they
names is released. Git pushes over SSH; the repository and the releases are
made through GitHub's REST API, with a classic token of the publishing account
(`public_repo` only) in `GH_TOKEN`.

The application fetches the catalog from `[publish] base_url` (built in) or
`BRT_CATALOG_URL` when it starts, and keeps the last one that held in
`packs/.catalog/`. A listed pack that is not installed is in the main menu
to download, with its picture and size; one installed in an older version
is there to update (by its update, or whole when there is none from the
installed version). Downloads resume, and are checked before they are put in
place. A working folder of the same id installed beside a sealed pack is the
one shown.

| 17 official packs (RTX 4090 machine) | Files | As folders | Sealed | Time |
| --- | ---: | ---: | ---: | ---: |
| First publication | 1,642 | 14,208 MB | 13,170 MB | 52 s |
| Published again, nothing changed | | | | under 1 s |
| Beach House, one 0.5 MB file changed | 202 (200 copied) | | 1,264 MB | 2 s; update 0.2 MB |
| Beach House downloaded from a `file://` catalog and checked | | | 1,264 MB | 2 s |

## Layers

A scene can have parts that are switched in and out while it runs: its
add-ons. A `[[layer]]` names one, and each `[[file]]` that belongs to it says
so. Every layer is downloaded with the pack, and its files are loaded with
the scene. So switching one is putting its entities into the world or taking
them out, not a load. The Scene menu has a button for each layer of the
shown scene, and `demo.layer` does the same from the dev API. A layer that
is off is not in the world at all. One too heavy to hold in memory unasked
says `preload = false`, and is loaded when it is first switched on. A layer
is off when the scene opens unless its `on` says otherwise.

A layer's files can come from an archive of their own (`into` keeps them
apart in the pack). A layer of ten thousand candles (point lights) and 19.5
million triangles, measured in a scene since removed, said `preload = false`
and loaded in a couple of seconds when first switched on. Its files' lights
were given a reach (`light_range`), without which they cannot be drawn at
all. A layer can also be the engine's own water ([`water.md`](water.md)).

A layer can be more than the GPUs of the reduced variant can draw: those
candles were 5 fps on a 5 GB shared-memory GPU. Such a layer says
`full_only = true`. Where the pack's fit is not "full" the Scene menu lists
it as "not on this GPU" and does not switch it on, and `demo.layer` reports
`"offered": false` with the reason. The dev API switches it on all the same,
which is how it is tested there.

A pack that gains a layer with a source of its own has to change its
`version`. An installed pack keeps the copy of the manifest it was installed
with; the engine's own manifest replaces it only when its version is later.
Where the installed files are all the later manifest names, nothing more
happens; where a source is not in yet, the pack shows as to be downloaded,
for that source alone.

## The low-end variant

A scene published with 4K textures needs gigabytes of GPU memory before a
triangle is drawn. A pack can offer a **low-end variant** (`[low_end]`): the
same scene, installed with every texture larger than the variant's size
reduced to it. It is one more fixed step of the install, after the download,
and it runs only where it is wanted:

- the manifest says what the scene needs as published (`[needs]`) and as the
  variant. The demo compares both with the GPU memory the driver lets it use
  (where a driver gives no such budget, as Mesa's RADV through wgpu, with the
  size of the GPU's memory). A pack's **fit** is `full`, `low_end`,
  `too_small`, or `unknown` for a pack that does not say what it needs;
- asked for from the dev API, a pack is installed as the variant this machine
  can hold. A machine that can hold the scene as published is not given less.
  The main menu's Download installs a pack as published;
- `--low-end` (with `--install` or `--scene`) asks for the variant outright,
  on any machine: to see what a small GPU will see.

What is reduced is found from the scene itself, the images its glTF files
name, and nothing that is already small enough is touched. Colour textures are
averaged in linear light, weighted by alpha so a cut-out's edge keeps its
colour; data textures (normals, roughness) as the numbers they hold. A pack
installed as published can be reduced afterwards; to have it as published
again, remove `packs/<id>/` and install it again.

A large scene (since removed), measured on an RTX 4090 at 1600x900: 5,441 MiB
of GPU memory as published, 1,069 MiB with its 72 textures at 1024, the pass
taking 3 seconds.

A pack whose files are prepared (converted, re-encoded) and cannot be
downloaded in that form is a whole folder in `packs/<id>/`, or a sealed
`<id>.pak` there. The official packs are such packs, placed by hand until
they are hosted on a CDN.

## The main menu

Started by a person with no scene named, the demo opens on its main menu: the
launcher (GPU and graphics API), then this, with no scene behind it. The
chosen demo's picture fills the screen.

- **The chosen demo**, over the picture's left: its name, what it is, and
  its features as tags, all from the manifest's `[page]`. Nothing in the menu
  is written for one demo. **Run demo** runs it. **Benchmark** runs it and
  measures it: twenty seconds from where the scene is looked at, the view
  swaying, never the camera tour. While the pack's files are not here the first button is
  **Download** with the size. It downloads them as they are published;
  nothing is reduced for the machine. A pack that uses more GPU memory than
  the GPU has says so in a notice over the buttons and can be run all the
  same. **What it shows** opens a panel at the right: what the demo
  demonstrates, what it tests, where it comes from and what it needs.
- **The strip**, along the foot: the demos as tiles, seven at a time, each
  with its picture, its name and "READY" or the size to download. A tile
  whose pack uses more GPU memory than the GPU has carries a "!" mark. A
  click on a tile chooses that demo, and Left and Right choose its
  neighbours. With more than seven demos the strip is a carousel: an arrow at
  each end moves it by a tile, as does the mouse wheel. An **All demos**
  button over its right end opens every demo as a grid, where a click chooses
  one and comes back. With seven demos or fewer there are no arrows and no
  button.
- **System**, at the top right: what this machine can run of the engine's
  render targets (ambient occlusion, upscaling, lighting), with the reason
  for each it cannot, as the renderer reports them.

The screen is drawn for 1600 by 900 and scaled as a whole to the window. Esc
goes back: from all the demos or the system to the chosen demo, and there it
shuts the panel.

What a `[page]` says is about the demo: its scene, its materials, its lights,
what moves in it. The render targets themselves (the ambient occlusion,
upscaling and lighting techniques) are in every demo and are not advertised
on one.

Running a demo closes the menu. From a demo, the Esc menu's "Main menu"
leaves the demo and comes back here: the menu never has a scene behind it,
and has no way back into one but to run it. It does not come up under
`--scene`, a benchmark, a capture plan or the dev API. There `demo.set
main_menu=on` shows it, `main_menu_demo=<id>` chooses a demo, `main_menu_view`
puts up `demos`, `all` or `system`, and `main_menu_details` opens the panel.
`--scene menu` starts such a run on the menu's own empty scene.

Where its first form was seen (12 December 2026, offscreen; the layout has
changed since, the checks behind it have not): an RTX 4090 and an RTX 3050 Ti (Vulkan), a BC-250 (RADV)
and an A18 Pro (Metal). The GPU memory mark and notice came up where they
should, for a pack (since removed) on the 4 GB RTX 3050 Ti (3.3 GB there),
on the BC-250 and on the A18 Pro (7.8 GB asked, 5.3 there). A pack (since
removed) was downloaded through its source on Windows, Linux and macOS in
seven to ten seconds, and its file matched the pinned SHA-256 on each.

Its present form (13 December 2026) was seen offscreen on the RTX 4090
(Vulkan) at 1600x900, 1280x720, 1024x768 and 2560x1080: the chosen demo, the
panel and the system. With seven stand-in packs added for the look and
taken away again, it showed the carousel at both ends, the All demos grid, a
demo to download and the GPU memory notice. Its buttons were not pressed (the dev
API has no pointer), and it has not been seen in a window or on the test machines.

## Showing a pack

- `--scene <id>` (or `BRT_SCENE=<id>`) opens the demo on it. Without it the
  demo opens on its main menu, with no scene. A benchmark started without a
  scene (`--benchmark`) measures the first installed pack.
- The main menu (from a scene, the Esc menu's "Main menu") is where a demo is
  chosen. A scene's own menus are about the scene that is shown: they list no
  other and have no way to another.
- The dev API: `demo.scenes` lists the packs (id, name, bundled or
  installed, cameras), `demo.scene` changes to one ([`dev-api.md`](dev-api.md)).

## The manifest

```toml
format = 1
id = "reading-room"         # lower case letters, digits, dashes
name = "Reading Room"       # what the menus show
version = "1.0.0"
summary = "A closed room lit through one wall of windows."
card = "card.jpg"           # the pack's title picture, in its folder
license = "CC0-1.0"         # SPDX name of the assets' licence

[view]
fov_degrees = 39.6          # vertical; default 60
far = 200.0                 # metres; default 1000
exposure_ev100 = 10.5       # in daylight; default 13.5

[sun]
azimuth_deg = 59.05         # 0 has the sun over +Z, 90 over +X
elevation_deg = 27.2        # above the horizon

[[file]]
path = "reading-room.glb"   # inside the pack, forward slashes
lamps = true

# What the scene needs as published, and the variant for a smaller GPU.
[needs]
gpu_memory_mib = 5441       # measured, with the scene up

[low_end]
texture_size = 1024         # every larger texture is brought down to this
gpu_memory_mib = 1069       # measured, with the reduced scene up

# Only for a pack whose files are fetched: where from, and what of it.
[[source]]
url = "https://example.org/scene-1.2.zip"
size = 3987608266
sha256 = "b8bb853884ab1566b3beb35666bd09882a4e0dc16661e4684e103792cf0229b9"
take = ["scene/main.gltf", "scene/main.bin", "scene/textures/*"]
strip = "scene/"

[[camera]]
name = "A desk by the window"
position = [2.576, 1.094, 4.466]
forward = [-0.252, 0.011, -0.968]
```

| Field | Meaning |
| --- | --- |
| `format` | The manifest format. This build reads 1 and refuses any other. |
| `id`, `name`, `version`, `summary`, `license` | Who the pack is. `id` is what `--scene` and the dev API take. |
| `card` | The pack's title picture, a file in its folder (16:9, 800 pixels wide is plenty): what the main menu shows it by. |
| `profile` | Behaviour the pack's assets need beyond the manifest, by a name the application knows. Left out, the manifest is the whole scene. A pack whose profile the build does not know is refused; the demo knows none (see "Profiles"). |
| `[view]` | The view the scene opens with: `fov_degrees`, `far`, `exposure_ev100`. Every scene opens in Fly from its first camera and can be walked and flown; `free_camera`, which kept the view on a pack's cameras, is still read and no longer does anything. `interior = true`: the scene is inside and lit by its own lamps only (a bunker, a cave; not a house with windows, which needs its sky): no atmosphere, sky light, sun, moon or clouds, no day and night (N does nothing), its lamps always on, and `exposure_ev100` held with no auto exposure. Cheaper to draw, and its dark stays dark: the outdoor sky's light would reach every corner of a room. `exposure_range = [low, high]`: how far auto exposure may move from `exposure_ev100`, in stops (below 0 brighter); `[0, 0]` holds the exposure as an Unreal level's post-process volume does. Left out, the application's wide range. `sky_light`: how strongly the sky lights the scene against the application's own (1), 0 to 20; for a level converted from Unreal, its sky light's intensity over 5 (the Beach House's 5 is the application's own). |
| `[sun]` | Where the sun stands when the scene opens: `azimuth_deg` (0 has the sun over +Z, 90 over +X) and `elevation_deg` (above the horizon). The clock (day and night) starts from there. `color`, the sunlight's colour as sRGB before the atmosphere reddens it (default white: a scene graded warm says so). This sun is the scene's day. |
| `[probe]` | A point the scene is captured from as it runs, whose picture then lights it: `position` (somewhere open in the middle of the space) and `strength` (0 to 4, default 1). The picture (a cubemap, its lamps lit) is the scene's surroundings: the light walls, floor and ceiling throw back and what glossy surfaces reflect, which the rasterised lighting has no other way to get. Unreal's sky light that captures the scene does the same. For a scene that is mostly one room or hall (it has no parallax: a reflection is right in direction, roughly in place). Solari traces that light itself and does not use it. |
| `[sun.night]` | The night the day/night change (N, the Scene menu's Day/Night button) takes the sun to, and back from to the day: `azimuth_deg` and `elevation_deg` (-90 to 0; -6 is the end of dusk, -18 full night; left out, -20 on the day sun's own arc, past the horizon nearest it), `seconds` (each way, 1 to 120; default 16), `clouds_faster` (how much faster the clouds drift at the height of the change, 1 to 100; default 20) and `exposure_ev100` (the camera's exposure at night: about 6 for a street of lamps, 9 to 10 for moonlight and a fire; left out, the engine's 6). The sun swings round and sinks together; the moon is always opposite it, so the night's azimuth decides where the moonlight comes from. |
| `[sky]` | The sky as a picture, in place of the engine's atmosphere (an Unreal level's HDRI Backdrop): `hdri` (a KTX2 cubemap in the pack, six square HDR faces; what is seen of the sky), `light` (a smaller copy of it, square and a power of two on a side, without the sun, that the scene is lit by; left out, the picture itself), `brightness` (cd/m² of the picture's 1, against the scene's lamps and sun; default 5000), `yaw_deg` (the picture turned about the vertical, the way `[sun] azimuth_deg` goes) and `clouds` (the engine's clouds over it; default off, as a picture of a sky has its own). The `[sun]` is still the sun: the picture's own sun is not a light. The sky lights the scene at the share the atmosphere's does (`[view] sky_light`), and goes down with the sun at night. Not with `interior`. |
| `[[file]]` | A glTF file of the scene: `path`, and optionally `translation`, `rotation_deg` (about Y, X, Z), `scale`. `lamps = true` has its materials searched for lamps, which come on at night. `indoors = true` says what is in the file is under a roof: the weather does not wet it ([`weather.md`](weather.md)). `animated = true` plays the file's first animation, repeating ([`animation.md`](animation.md)). `optional = true` lets the pack be whole without the file: one that is not hosted yet and is put in by hand, whose layer says "not installed" where it is missing. `layer` is the id of the layer it belongs to. `light_range` is how far its point lights reach, in metres, where the file gives them no reach of their own. A camera or a directional light in the file is taken out: the view and the sun are the engine's. |
| `[[water]]` | A sheet of water, which the engine makes ([`water.md`](water.md)): `centre` (x, the height of its level, z) and `size` (x, z), and optionally `flow` (x, z, metres a second), `color` (sRGB, what deep water looks like), `clarity` (metres one sees into it), `waves` (how rough with ripples, 0 to 1), `wave_length` (metres, the larger ripples; 1.6), and `rise_from` with `rise_seconds` (it comes up from that far under its height). How it looks: `foam` (0 to 1; 0.5, and 0.5 and over is all the foam it makes), `reflect` (the scene mirrored in it: without the key the GPU's fit decides, on where the pack runs as published; `false` never; `true` asks for it, and a GPU that runs the pack with reduced textures still goes without), `reflection` (how much of the mirror shows, 0 to 1; 1), `edge_foam` (foam where the water meets something, 0 to 2; 0.8), `edge_foam_depth` (how far under the surface that something has to come, 0 to 2 metres; 0.1) and `shore_foam` (foam a shore's waves leave, 0 to 2; 1). `above_ground` puts its level that many metres over the pack's `[terrain]` at its centre, in place of `centre`'s height; a sheet with a shore over the terrain, or one that fills, takes its bed from the terrain's heights and does not read the scene's meshes. A swell: `swell` (metres from trough to crest; 0 is level), `swell_length` (metres, the longest wave), `swell_towards` (x, z) and `chop` (how sharp the crests, 0 to 1), `pace` (how fast the water's clock runs, 0.25 to 4; 1 as nature has it, 2 a livelier sea, much past 3 a film run fast). `shore = true` has the ground under it read, so its waves ease in the shallows and foam washes its shore; `endless = true` draws it on to the horizon. `fills = true` makes it water that fills the ground under it from the scene's springs: `centre`'s height is then its brim, `cell` the side of a cell of it in metres, and `filled_to` the height it stands at when the scene opens (without one it starts dry). `layer` is the id of the layer it belongs to; without one it is part of the scene. What it is made of: `liquid` (`water`, `ocean`, `emerald`, `diamond`, `swamp`, `poison`, `lava`, `tar`, `oil`, `blood`, `mud`, `acid`, `molten_metal`, `glacial`, `hot_spring`, `mercury`), a preset of every key of its look; any key the sheet also gives wins ([`water.md`](water.md#liquids)). Unsaid, the look keys are water's as before. A liquid's keys: `roughness` (0 to 1), `ior` (1 to 3), `viscosity` (0 to 1), `foam_color` (sRGB), `glow` (nits, 0 to 1000000), `temperature` (0, or 600 to 4000 kelvin) or `glow_color` (sRGB), `crust` (0 to 1), `crust_size` (metres) and `crust_color`, `slag` (0 to 1), `slag_size` and `slag_color`, `rim` (0 to 2 metres) and `rim_color`, `bubbles` (0 to 1) and `bubble_size` (metres, at most 5), `shimmer` (0 to 1), `shallow_color` (sRGB), `silt` (0 to 1), `sheen` (0 to 1), `metallic` (0 to 1), `form` (`ripples`, `lumps`, `swells`, `folds`, `ropes`, `still`) with `relief` (0 to 2 metres), `relief_size` (metres) and `relief_speed` (0 to 4), and `trail` (0 to 7 seconds). Colours are sRGB, each from 0 to 1. |
| `[[float]]` | Nodes of the scene's files that ride the water: `node` (every node whose name starts with this), and optionally `draught` (metres its origin sits under the surface), `size` (its own x and z on the water, metres; the surface is read across it), `lean` (how much it leans with the surface, 0 to 1), `lag` (seconds it takes to follow: a heavy thing), `keel` (metres its lowest point is under its origin: it sits on the ground where the water is too shallow) and `stirs` (how much it stirs the water as it moves, 0 to 1 and over: rings and a wake). |
| `[[spring]]` | Lets water into a sheet that fills, or out of it: `position` and `rate` (cubic metres a second; under 0 it drains), and optionally `radius` (metres) and a turn: `every` (seconds), with `from` and `until` within it. `layer` is the id of the layer it belongs to. |
| `[[sequence]]` | A geometry cache, a mesh that is a different mesh every frame ([`geometry-cache.md`](geometry-cache.md)): `path` (a `.geocache` in the pack), and optionally `speed` (against the speed it was made for), `repeat` (default true) and `hold` (seconds on its last frame before it starts again). `layer` is the id of the layer it belongs to. Its file may be missing where the pack is otherwise whole: the layer is then listed as not installed. |
| `[[scatter]]` | Many copies of a few meshes ([`scatter.md`](scatter.md)): `table` (a `.scatter` file in the pack, every copy the scene places) and `prototypes` (the glTF file whose named meshes it copies, each with its levels of detail). What is drawn of it is the engine's to decide as it runs; a pack says nothing about that. `layer` is the id of the layer it belongs to; without one it is part of the scene. |
| `[terrain]` | Ground the engine makes ([`terrain.md`](terrain.md)): `size` (x, z, metres, about the origin), and optionally `spacing` (metres between heights, default 0.5), `seed`, `relief` (how far the noise lifts and lowers it, metres, default 6), `feature` (how wide its largest hills are, default 120 m), `roughness` and `ridges` (0 to 1), `warp` (how far hills are pushed out of round, default 20 m), `chunk` (the side of a chunk of its mesh, default 32 m) and `blend` (how far two layers blend where they meet, in their height maps, default 0.25). Ground brought in whole (an exported Unreal landscape) has `heightmap` (a 16-bit greyscale PNG in the pack, first row at the least z), `height_range` (the metres its least and greatest values stand for) and `centre` (x, z, where the ground's middle is; default the origin); `size` is then the metres from its first column (row) to its last, noise and spacing are not used, there are no `[[terrain.shape]]`, and every layer has `weights`. `textured` (as a `[[material]]`'s) says how the layers' textures are laid; left out, imported ground is drawn as authored (its own repeat at every distance, no cells, no wander) and ground made by the engine keeps bevy_terrain2's laying (cells, sizes that grow past 12 m, wander). A pack with `[terrain]` needs no `[[file]]`. |
| `[[terrain.layer]]` | A layer of the ground's look, up to eight; the first lies wherever no other does: `name`, `textures` (a path in the pack to `<textures>_colour.jpg`, `_normal.jpg` and `_data.jpg`: red roughness, green height, blue occlusion), `metres` (one repeat, default 2.5), and where it lies: `slope` (degrees, from and to), `height` (metres, from and to), `marks` (the shapes' marks it lies on, whatever else), `patches` (0 to 1) with `patch_metres`, `strength`; and `tint` (what its colour is multiplied by, sRGB). `extension` is `jpg` (the default) or `png`. On imported ground, `weights` (an image in the pack, how much of the layer lies where over the heightmap's area, first row at the least z) takes the place of the rules. `normal_metres`: the repeat of its normal and data maps where it is not `metres` (an exported landscape layer that reads its normals at another tiling than its colour). |
| `[[terrain.shape]]` | A shape laid over the ground by hand, by `kind`. `hill`: `at` (x, z), `radius`, `height` (under 0 a hollow), `mark`. `flat`: `at`, `radius`, `height` (without one, the ground's own there), `edge` (metres it eases over), `mark`. `stream`: `course` (points, x and z, from its source down), `width`, `depth`, `banks` (metres each side), `mark` for its bed and `banks_mark`; its bed only ever falls. `path`: `course`, `width`, `mark`; level across. `rim`: `width` and `height`, higher ground along the edge to close the view. |
| `[[species]]` | A kind of plant the engine grows ([`vegetation.md`](vegetation.md)): `id`, `form` (`conifer`, `broadleaf` or `grass`), `height` (metres), and optionally `crown` (how far it reaches out, a share of its height; for grass how far its blades spread), `crown_base` (where the crown begins, a share of its height), `card` (a leaf card's length, metres), `leafiness` (0 to 1), `bark` (`_colour.jpg` and `_normal.jpg` in the pack) with `bark_tile` (metres) and `bark_tint`, `foliage` (the leaves' atlas: `_colour.jpg`, `_normal.jpg`, `_opacity.jpg`), `tip` (`up` or `right`: which way a leaf points on the atlas), `tint`, `variants` (how many differently grown ones, default 3) and `seed`. |
| `[[rock]]` | Boulders the engine makes: `id`, `textures` (`_colour.jpg` and `_normal.jpg`), and optionally `radius` (metres at scale 1), `variants` and `seed`. |
| `[[growth]]` | Where a `species` (or a `rock`) grows over the terrain, and how thickly ([`scatter.md`](scatter.md)): `density` (to a square metre where it does best), `spacing` (the least distance between two of these, metres), and optionally `scale` (the least and the most), `footprint` (metres kept clear round one at scale 1, against every rule's copies), `lean` (degrees from upright at most), `follow_ground` (how much it lies with the slope, 0 to 1), `sink` (metres set into the ground), `on` (the ground layers it grows on, each with how well, 0 to 1), `avoid` (marks it keeps off), `slope` (degrees, from and to), `patches` (0 to 1) with `patch_metres`. The rules are grown in order of the largest footprint first. |
| `[[layer]]` | A part of the scene switched in and out while it runs: `id`, `name`, `summary`, `on` (shown when the scene opens; default off), `preload` (its files loaded with the scene; default true), and `full_only` (offered only on a GPU that runs the pack as published; default false). |
| `[page]` | What the main menu says of the demo, all of it words and a picture: `tagline` (one line under its name: what it is for), `about` (what the scene is and how to use it), `demonstrates` and `tests` (lists, a line each: what it shows, and what running it tries), `features` (the rendering features it uses, by name) and `picture` (a second picture, to fill the screen behind the demo when it is chosen, a file in the pack; the card's is used without one). The demo lays them out; nothing in the demo is written for one pack. |
| `[needs]` | `gpu_memory_mib`: GPU memory in use with the scene up, as measured. What a pack's fit on a machine is judged by; a pack without it is not judged. |
| `[low_end]` | The variant for a GPU that cannot hold the scene as published: `texture_size`, the pixels on the longer side every larger texture is reduced to, and `gpu_memory_mib` for the reduced scene. Left out, the pack is installed one way. |
| `[[source]]` | A download the pack's files are taken from: `url` (`https://`, or `file://` for a local archive), `size` in bytes and `sha256`. A zip (the default) names the files it wants in `take`, as globs over the names in the archive (`*` within a folder, `**` across folders), what to drop from the front of each in `strip`, and the folder of the pack they go in in `into`. `archive = "file"` is a single file used as it is, put at `path`. |
| `[[camera]]` | A static camera: `name`, and `position` with `look_at` or `forward`; or `orbit = { centre, radius, period, tilt_deg }`, a camera that turns by itself on a circle, looking outwards; `inwards = true` has it look at the centre, and `swing_deg` has it go to and fro over that arc of the circle (about the side towards +Z) and not round it. `fov_degrees` where the camera's own field of view differs from the view's. The first is where the scene opens. A pack without one is looked at from standing height. |
| `[[light]]` | A lamp the scene file does not hold: `kind` (`point`, `spot` or `area`), `position`, `lumens`; `look_at` for a spot and an area light; `size` (width and height in metres) for an area light; `color` (linear RGB), `range`, `cone_deg` (a spot's half angle), `shadows` (point and spot; Bevy's area lights cast none), `night` (on only at night, as a lamp: off by day, coming on one by one as the sun goes down), `name`, `layer`. |
| `[[decal]]` | An image laid on whatever surface is there: `image` (a file in the pack, with transparency), `position` (a point on the surface), `normal` (the way the surface faces), `size` in metres, `turn_deg` about the normal, `name`, `layer`. The image's top is up a wall and away from the view on a floor. |
| `[[fog]]` | Fog with depth in a box: `centre`, `size`, `density` (the share of light it sends another way in each metre: 0.02 a haze, 0.1 a mist), `color`, `name`, `layer`. The sun's shafts show in it. |
| `[[material]]` | What a material has that a scene file cannot say, by the material's `name` in the file: `depth_map` (a height map in the pack, white is high) with `parallax_depth` for parallax mapping; `diffuse_transmission` (0 to 1) for paper, leaves and cloth, through which shadows then show; `blend` (`multiply` for a filter such as tinted glass, which is then unlit: its colour is what it lets through; `add` for light), where a scene file can only say "blended"; `textured` for how its textures are laid ([`bevy_textures`](../crates/bevy_textures/README.md)): `textured = {}` lays the surface in hexagonal cells that each shift and turn their own copy of the material's textures, so it does not repeat; draws the texture larger past a distance, so the surface has shapes from afar; and lets its brightness wander over metres. Each part has its numbers and is left out by a 0: `cells` (to one repeat; 0 is what bricks and planks want), `turn_deg`, `contrast`; `scales_from` (metres up to which the texture is its own size), `scales_step`, `relief`; `wander` and `wander_metres`. `detail_normal` (a normal map in the pack) with `detail_metres` (one repeat in the world, default 1), `detail_strength` (default 1) and `detail_green_down` (its green points down, as Unreal's and DirectX's normal maps do): a second normal map laid over the surface from the world, on three planes, as engines give large rocks and buildings their fine relief (bevy_textures' `DetailNormal`). |
| `[[fire]]` | A fire the engine makes ([`fire.md`](fire.md)): `kind` (`candle`, `torch`, `brazier`, `campfire`, `bonfire`), `position` (its base), and optionally `name`, `scale` (0.05 to 20), `brightness` (0 to 100), `light` and `smoke` (default on), `fuel` (logs, coals and stones; default off, as a scene brings its own), `wind` (metres a second), `night` (lit only at night: out by day) and `layer`. The flames are a fire simulated as the application starts, played on cards; the sparks and smoke are particles. |
| `[[effect]]` | An effect as its author made it ([`vfx.md`](vfx.md)): `file` (an `*.effect.json` in the pack, converted from Unreal's particle systems; its textures lie beside it), `position`, and optionally `name`, `brightness` (0 to 100), `night` (only at night: by day it makes no new particles, so a fire dies down, and it starts again at dusk) and `layer`. |
| `[effects]` | What the scene's cameras do to the picture: `[effects.focus]` (`distance`, `f_stops`, `bokeh`), `[effects.shutter]` (`angle`, `samples`), `[effects.air]` (`density`, `color`, `reach`, `shafts`: fog round the view), `[effects.haze]` (haze over distance, thinner higher up, as an Unreal level's exponential height fog: `density`, how much of the light it takes in each metre at `height` (y, metres), `falloff` per metre, so that at height y it takes `density * e^(-falloff * (y - height))`, and what is d metres off keeps e^(-that * d); `color` (linear) and `brightness` (cd/m² of `color` 1; default 5000), and a `second = { density, height, falloff }` layer on top. Drawn as Bevy's distance fog at the thickness it has at the camera's height; the sky is not hazed), `vignette`, `chromatic_aberration`, `[effects.grade]` (`temperature` and `tint`, where 0.02 is plain to see; `saturation`). What is left out is not done. |

A field the format does not have is an error, not ignored: a manifest that
reads is a manifest the build understands whole.

The last five rows are made into the scene by `bevy_render_targets`
(`dress`, with its `packs` feature), not by the demo: a game that takes a
pack calls `dress::spawn_light`, `spawn_decal`, `spawn_fog`,
`MaterialExtras::set` and `dress::scene_effects` and has the same scene. In
the demo a lamp, a decal or a fog volume that names a `layer` is always
shown; coming and going with the layer is not built.

## Profiles

A profile is engine-side behaviour that is not data: a name the application
knows, which a pack asks for with `profile`. The key remains in the format,
but the demo knows no profile now. Everything a scene needs is in its
manifest and its prepared files, and a pack that asks for a profile is
refused.

## What is still to come

- **More preparing.** Textures to GPU block formats with mip chains, and a
  scene file's repairs, as further fixed steps of the install: what lets a
  scene that needs them be downloaded from its source.
- **Hosting.** The official packs on a CDN, in place of installing them by
  hand.
- **Weather and tours** as manifest entries.
