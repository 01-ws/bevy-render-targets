# Scene packs

A **pack** is a demo's folder: a manifest, `pack.toml`, and the assets
the manifest names. The main menu shows whatever packs the demo finds; adding
a demo is adding a folder, and nothing in the demo's code names one.

The format and the code that finds and reads packs are the library crate
[`bevy_render_packs`](../crates/bevy_render_packs/README.md). The demo is one
consumer of it, and uses nothing a game could not.

## Where packs are

Under the folder that holds `assets/` (the project root for `cargo run`, the
executable's folder in a package):

| Folder | What | Read as |
| --- | --- | --- |
| `assets/packs/<id>/` | Bundled: shipped with the demo. The Proving Ground whole (the Range and the Gallery, two yards of one pack); the Classroom and Sponza as manifests that say where their files are downloaded from. | `packs/<id>/<file>` |
| `packs/<id>/` | Installed afterwards: a download, or a clone of a pack's repository. Not part of this repository. | `packs://<id>/<file>` |

`BRT_PACKS=<folder>` names another folder for the installed packs. A pack is
gigabytes, and a machine has more than one build on it (a developer's tree, a
package, the next package). With the variable they share one folder of packs,
and what one of them downloaded the others have. Without it each build has
its own `packs` and knows nothing of another's. A package built on a machine
whose tree has Sponza installed offers to download Sponza. It does not list a
pack whose manifest is not bundled (the Bistro) at all. For a
package that is tried where it was built, `cargo xtask dist --link-packs`
links the tree's installed packs into it.

An installed pack replaces a bundled one of the same id. A folder whose
manifest does not read is reported at start and left out; the demo runs with
the rest.

Every pack but the bundled one is a repository of its own, with its own
licence and attribution files: nothing about a pack's licence is kept here.

## Installing a pack

A pack's repository is small: its manifest and its notices. The heavy files
do not travel with it. The manifest says where each comes from, a
`[[source]]` with a URL, a size and a SHA-256, and which files of that archive
the pack wants. Installing downloads them from their own publisher. Sponza's
scene comes from Intel's download, as Intel publishes it, and nothing of it
is hosted or passed on by this project.

A pack the demo has a manifest for but not the files of is **available**. It
is in the main menu with its download size, and asking for it installs it:

| How | What happens |
| --- | --- |
| The main menu's **Download** button | The pack is downloaded in the background, as published. The button shows the stage and the percentage. The demo stays in the main menu, and the pack is run when the person says. |
| `bistro.scene` in the dev API | The pack is downloaded in the background while the scene that is up stays up. The demo changes to the pack when it is in. |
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
cargo run -p bevy_render_packs --bin brt-pack -- make packs/sponza sponza.pak
brt-pack list sponza.pak              # what it says of itself
brt-pack check sponza.pak             # read all of it, every file against its checksum
brt-pack unpack sponza.pak <packs>    # install it: <packs>/sponza
```

A pak becomes a pack in three ways: `brt-pack unpack`; the demo's
`--install <file.pak>`; or by lying in the folder of installed packs, where
the demo unpacks it at its next start. Each time every file is held against
its checksum as it is written, into a folder beside the pack's own. Only
when all of it is there and right does it take the pack's place: what was
installed before is still there if anything fails. A pak with a file its
checksums do not name is refused. A pack's folder that is a link is not
replaced. A pack that is this very pak already is left as it is.

| Pack | Files | As a folder | As a pak |
| --- | --- | --- | --- |
| Bistro 1.0.3 | 570 | 1,975 MB | 1,845 MB |
| Sponza 0.5.0, with every layer | 177 | 4,985 MB | 4,247 MB |

(RTX 4090 machine, one core.) What it is not yet: read in place. A pak is
unpacked to be used, so an installed pack takes its size twice while the pak
is kept. Mounting one as the asset source, and a compression that does
better than deflate on scene buffers, are the next steps.

## Layers

A scene can have parts that are switched in and out while it runs: its
add-ons. A `[[layer]]` names one, and each `[[file]]` that belongs to it says
so. Every layer is downloaded with the pack, and its files are loaded with
the scene. So switching one is putting its entities into the world or taking
them out, not a load. The Scene menu has a button for each layer of the
shown scene, and `bistro.layer` does the same from the dev API. A layer that
is off is not in the world at all. One too heavy to hold in memory unasked
says `preload = false`, and is loaded when it is first switched on. A layer
is off when the scene opens unless its `on` says otherwise.

Sponza has five. Four are Intel's curtains, ivy, cypress and candles add-ons,
each from its own archive (`into` keeps their files apart in the pack). The
candles say `preload = false`: ten thousand point lights and 19.5 million
triangles, loaded in a couple of seconds when first switched on. They are
given a reach (`light_range`), without which they cannot be drawn at all. The
fifth is High water, the engine's own water ([`water.md`](water.md)). The
volumetric explosion is not in, and the animated knight was in and was
dropped.

A layer can be more than the GPUs of the reduced variant can draw: the
candles are 5 fps on a 5 GB shared-memory GPU. Such a layer says
`full_only = true`. Where the pack's fit is not "full" the Scene menu lists
it as "not on this GPU" and does not switch it on, and `bistro.layer` reports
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

Sponza, measured on an RTX 4090 at 1600x900: 5,441 MiB of GPU memory as
published, 1,069 MiB with its 72 textures at 1024, the pass taking 3 seconds.

A pack whose files are prepared (converted, re-encoded) and cannot be
downloaded in that form is a whole folder in `packs/<id>/`. The Bistro is
one for now, and it is not hosted yet.
[`scripts/packs/README.md`](../scripts/packs/README.md) has its small files
and says which script makes the large ones.

## The main menu

Started by a person with no scene named, the demo opens on its main menu: the
launcher (GPU and graphics API), then this, with no scene behind it. The
chosen demo's picture fills the screen.

- **The chosen demo**, over the picture's left: its name, what it is, and
  its features as tags, all from the manifest's `[page]`. Nothing in the menu
  is written for one demo. **Run demo** runs it. **Benchmark** runs it and
  measures it: the tour where the scene has one (the Bistro's street), and
  otherwise twenty seconds from where the scene is looked at, the view
  swaying. While the pack's files are not here the first button is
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
`--scene`, a benchmark, a capture plan or the dev API. There `bistro.set
main_menu=on` shows it, `main_menu_demo=<id>` chooses a demo, `main_menu_view`
puts up `demos`, `all` or `system`, and `main_menu_details` opens the panel.
`--scene menu` starts such a run on the menu's own empty scene.

Where its first form was seen (12 December 2026, offscreen; the layout has
changed since, the checks behind it have not): an RTX 4090 and an RTX 3050 Ti (Vulkan), a BC-250 (RADV)
and an A18 Pro (Metal). The GPU memory mark and notice came up where they
should: Sponza on the 4 GB RTX 3050 Ti (3.3 GB there), on the BC-250 and on
the A18 Pro (7.8 GB asked, 5.3 there). The
Classroom was downloaded through its source on Windows, Linux and macOS in
seven to ten seconds, and its file matched the pinned SHA-256 on each.

Its present form (13 December 2026) was seen offscreen on the RTX 4090
(Vulkan) at 1600x900, 1280x720, 1024x768 and 2560x1080: the chosen demo, the
panel and the system. With seven stand-in packs added for the look and
taken away again, it showed the carousel at both ends, the All demos grid, a
demo to download and the GPU memory notice. Its buttons were not pressed (the dev
API has no pointer), and it has not been seen in a window or on the test machines.

## Showing a pack

- `--scene <id>` (or `BISTRO_SCENE=<id>`) opens the demo on it. Without it the
  demo opens on its main menu, with no scene. A run that is not a person's
  (the dev API, a plan, a benchmark) opens on the Proving Ground.
- The main menu (from a scene, the Esc menu's "Main menu") is where a demo is
  chosen. A scene's own menus are about the scene that is shown: they list no
  other and have no way to another.
- The dev API: `bistro.scenes` lists the packs (id, name, bundled or
  installed, cameras), `bistro.scene` changes to one ([`dev-api.md`](dev-api.md)).

## The manifest

```toml
format = 1
id = "classroom"            # lower case letters, digits, dashes
name = "Classroom"          # what the menus show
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
path = "classroom2.glb"     # inside the pack, forward slashes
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
name = "A pupil's desk"
position = [2.576, 1.094, 4.466]
forward = [-0.252, 0.011, -0.968]
```

| Field | Meaning |
| --- | --- |
| `format` | The manifest format. This build reads 1 and refuses any other. |
| `id`, `name`, `version`, `summary`, `license` | Who the pack is. `id` is what `--scene` and the dev API take. |
| `card` | The pack's title picture, a file in its folder (16:9, 800 pixels wide is plenty): what the main menu shows it by. |
| `profile` | Behaviour the pack's assets need beyond the manifest, by a name the application knows. Left out, the manifest is the whole scene. A pack whose profile the build does not know is refused. |
| `[view]` | The view the scene opens with: `fov_degrees`, `far`, `exposure_ev100`. Every scene opens in Fly from its first camera and can be walked and flown; `free_camera`, which kept the view on a pack's cameras, is still read and no longer does anything. |
| `[sun]` | Where the sun stands when the scene opens: `azimuth_deg` (0 has the sun over +Z, 90 over +X) and `elevation_deg` (above the horizon). The clock (day and night) starts from there. `color`, the sunlight's colour as sRGB before the atmosphere reddens it (default white: a scene graded warm, as the Bistro is, says so). |
| `[[file]]` | A glTF file of the scene: `path`, and optionally `translation`, `rotation_deg` (about Y, X, Z), `scale`. `lamps = true` has its materials searched for lamps, which come on at night. `indoors = true` says what is in the file is under a roof: the weather does not wet it ([`weather.md`](weather.md)). `animated = true` plays the file's first animation, repeating ([`animation.md`](animation.md)). `optional = true` lets the pack be whole without the file: one that is not hosted yet and is put in by hand, whose layer says "not installed" where it is missing. `layer` is the id of the layer it belongs to. `light_range` is how far its point lights reach, in metres, where the file gives them no reach of their own. A camera or a directional light in the file is taken out: the view and the sun are the engine's. |
| `[[water]]` | A sheet of water, which the engine makes ([`water.md`](water.md)): `centre` (x, the height of its level, z) and `size` (x, z), and optionally `flow` (x, z, metres a second), `color` (sRGB, what deep water looks like), `clarity` (metres one sees into it), `waves` (how rough with ripples, 0 to 1), and `rise_from` with `rise_seconds` (it comes up from that far under its height). `above_ground` puts its level that many metres over the pack's `[terrain]` at its centre, in place of `centre`'s height; a sheet with a shore over the terrain, or one that fills, takes its bed from the terrain's heights and does not read the scene's meshes. A swell: `swell` (metres from trough to crest; 0 is level), `swell_length` (metres, the longest wave), `swell_towards` (x, z) and `chop` (how sharp the crests, 0 to 1). `shore = true` has the ground under it read, so its waves ease in the shallows and foam washes its shore; `endless = true` draws it on to the horizon. `fills = true` makes it water that fills the ground under it from the scene's springs: `centre`'s height is then its brim, `cell` the side of a cell of it in metres, and `filled_to` the height it stands at when the scene opens (without one it starts dry). `layer` is the id of the layer it belongs to; without one it is part of the scene. |
| `[[float]]` | Nodes of the scene's files that ride the water: `node` (every node whose name starts with this), and optionally `draught` (metres its origin sits under the surface), `size` (its own x and z on the water, metres; the surface is read across it), `lean` (how much it leans with the surface, 0 to 1), `lag` (seconds it takes to follow: a heavy thing), `keel` (metres its lowest point is under its origin: it sits on the ground where the water is too shallow) and `stirs` (how much it stirs the water as it moves, 0 to 1 and over: rings and a wake). |
| `[[spring]]` | Lets water into a sheet that fills, or out of it: `position` and `rate` (cubic metres a second; under 0 it drains), and optionally `radius` (metres) and a turn: `every` (seconds), with `from` and `until` within it. `layer` is the id of the layer it belongs to. |
| `[[sequence]]` | A geometry cache, a mesh that is a different mesh every frame ([`geometry-cache.md`](geometry-cache.md)): `path` (a `.geocache` in the pack), and optionally `speed` (against the speed it was made for), `repeat` (default true) and `hold` (seconds on its last frame before it starts again). `layer` is the id of the layer it belongs to. Its file may be missing where the pack is otherwise whole: the layer is then listed as not installed. |
| `[[scatter]]` | Many copies of a few meshes ([`scatter.md`](scatter.md)): `table` (a `.scatter` file in the pack, every copy the scene places) and `prototypes` (the glTF file whose named meshes it copies, each with its levels of detail). What is drawn of it is the engine's to decide as it runs; a pack says nothing about that. `layer` is the id of the layer it belongs to; without one it is part of the scene. |
| `[terrain]` | Ground the engine makes ([`terrain.md`](terrain.md)): `size` (x, z, metres, about the origin), and optionally `spacing` (metres between heights, default 0.5), `seed`, `relief` (how far the noise lifts and lowers it, metres, default 6), `feature` (how wide its largest hills are, default 120 m), `roughness` and `ridges` (0 to 1), `warp` (how far hills are pushed out of round, default 20 m), `chunk` (the side of a chunk of its mesh, default 32 m) and `blend` (how far two layers blend where they meet, in their height maps, default 0.25). A pack with `[terrain]` needs no `[[file]]`. |
| `[[terrain.layer]]` | A layer of the ground's look, up to eight; the first lies wherever no other does: `name`, `textures` (a path in the pack to `<textures>_colour.jpg`, `_normal.jpg` and `_data.jpg`: red roughness, green height, blue occlusion), `metres` (one repeat, default 2.5), and where it lies: `slope` (degrees, from and to), `height` (metres, from and to), `marks` (the shapes' marks it lies on, whatever else), `patches` (0 to 1) with `patch_metres`, `strength`; and `tint` (what its colour is multiplied by, sRGB). |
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
| `[[light]]` | A lamp the scene file does not hold: `kind` (`point`, `spot` or `area`), `position`, `lumens`; `look_at` for a spot and an area light; `size` (width and height in metres) for an area light; `color` (linear RGB), `range`, `cone_deg` (a spot's half angle), `shadows` (point and spot; Bevy's area lights cast none), `name`, `layer`. |
| `[[decal]]` | An image laid on whatever surface is there: `image` (a file in the pack, with transparency), `position` (a point on the surface), `normal` (the way the surface faces), `size` in metres, `turn_deg` about the normal, `name`, `layer`. The image's top is up a wall and away from the view on a floor. |
| `[[fog]]` | Fog with depth in a box: `centre`, `size`, `density` (the share of light it sends another way in each metre: 0.02 a haze, 0.1 a mist), `color`, `name`, `layer`. The sun's shafts show in it. |
| `[[material]]` | What a material has that a scene file cannot say, by the material's `name` in the file: `depth_map` (a height map in the pack, white is high) with `parallax_depth` for parallax mapping; `diffuse_transmission` (0 to 1) for paper, leaves and cloth, through which shadows then show; `blend` (`multiply` for a filter such as tinted glass, which is then unlit: its colour is what it lets through; `add` for light), where a scene file can only say "blended"; `textured` for how its textures are laid ([`bevy_textures`](../crates/bevy_textures/README.md)): `textured = {}` lays the surface in hexagonal cells that each shift and turn their own copy of the material's textures, so it does not repeat; draws the texture larger past a distance, so the surface has shapes from afar; and lets its brightness wander over metres. Each part has its numbers and is left out by a 0: `cells` (to one repeat; 0 is what bricks and planks want), `turn_deg`, `contrast`; `scales_from` (metres up to which the texture is its own size), `scales_step`, `relief`; `wander` and `wander_metres`. |
| `[effects]` | What the scene's cameras do to the picture: `[effects.focus]` (`distance`, `f_stops`, `bokeh`), `[effects.shutter]` (`angle`, `samples`), `[effects.air]` (`density`, `color`, `reach`, `shafts`: fog round the view), `vignette`, `chromatic_aberration`, `[effects.grade]` (`temperature` and `tint`, where 0.02 is plain to see; `saturation`). What is left out is not done. |

A field the format does not have is an error, not ignored: a manifest that
reads is a manifest the build understands whole.

The last five rows are made into the scene by `bevy_render_targets`
(`dress`, with its `packs` feature), not by the demo: a game that takes a
pack calls `dress::spawn_light`, `spawn_decal`, `spawn_fog`,
`MaterialExtras::set` and `dress::scene_effects` and has the same scene. In
the demo a lamp, a decal or a fog volume that names a `layer` is always
shown; coming and going with the layer is not built.

## Profiles

A profile is engine-side behaviour that is not data yet. There is one.

`profile = "bistro"`: the Bistro's two scene files are fitted to one scale,
the dining room's copy of the building taken out, the materials repaired
(normal maps, finishes, glass, drinks), the street and the dining room given
their light probes, and the cameras are the seven the tour and the benchmark
are measured on. These are to move out of the engine: the repairs into the
pack's prepared assets, the cameras and the tour into its manifest.

## What is still to come

- **More preparing.** Textures to GPU block formats with mip chains, and a
  scene file's repairs, as further fixed steps: what lets the Bistro be
  downloaded from its source.
- **Weather and tours** as manifest entries.
- **The Bistro's tools.** `scripts/fetch_bistro.ps1`, `scripts/prepare_bistro.js`
  and `crates/bistro_texprep` prepare the Bistro's assets and still live here;
  they belong with the pack.
