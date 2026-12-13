# Scatter

`bevy_render_scatter` ([crate](../crates/bevy_render_scatter)) draws a
scene's scatter: a forest, grass, moss, anything that is a few meshes many
times. It takes the scene's placement whole, every copy its author put
down, and decides as the game runs what of it to draw, from where the camera
is. Nothing is chosen for a camera or a GPU when the files are made.

It draws nothing itself. Each copy that is drawn is an ordinary entity with
a `Mesh3d` and a `StandardMaterial`, and Bevy does the rest: it draws
entities that share a mesh and a material together as instances and culls
them on the GPU.

```rust
use bevy::prelude::*;
use bevy_render_scatter::{Scatter, ScatterDetail, ScatterPlugin, ScatterViewer};

app.add_plugins(ScatterPlugin);
app.insert_resource(ScatterDetail::HIGH);
commands.spawn((Camera3d::default(), ScatterViewer));
commands.spawn(Scatter {
    table: asset_server.load("forest.scatter"),
    prototypes: asset_server.load("trees.glb"),
});
```

## The rule

A copy's **size** is the width of its bounding sphere on the viewer's
screen, in pixels. `ScatterDetail` is five numbers, and every copy of every
scatter is put to them:

| Field | What it decides |
| --- | --- |
| `triangles_per_pixel` | A copy may have so many triangles for each pixel it covers. It is drawn at the finest of its levels within that. Where even its coarsest level has more, a share of the copies is drawn instead. |
| `full_pixels` | At this size and above every copy is drawn. Below it copies overlap more than they show, and the share drawn falls with the area a copy covers; those drawn are enlarged, by four parts in ten at most, to keep the ground covered. |
| `least_pixels` | Below this size nothing is drawn. |
| `shadow_pixels` | At this size and above a copy casts shadows. |
| `most_triangles`, `most_entities` | What all scatters may come to together. The rule alone follows the scene: where plants stand thick, or the view is a narrow one, it asks for more than a GPU has. Then it is scaled down for all of them alike, a fifth at a time, until it fits: everything is still there, coarser and thinner. |

There are four settings of it, `ScatterDetail::LOW` to `ULTRA`
(`DetailPreset` names them for a menu). They differ more in how many copies
are drawn than in how each is drawn: a plant reduced past what its leaves
can take reads as broken, and fewer whole plants do not.

| | Triangles a pixel | Full at | Most triangles | Most entities |
| --- | --- | --- | --- | --- |
| Low | 0.012 | 320 px | 8 million | 80,000 |
| Medium | 0.025 | 220 px | 20 million | 160,000 |
| High | 0.045 | 150 px | 45 million | 260,000 |
| Ultra | 0.1 | 80 px | 120 million | 400,000 |

`ScatterStats` says what it came to this frame: copies in the tables, copies
and entities in the world, their triangles, and `scale` (1, or less where
the rule was scaled down to fit). **A measurement of a scene with scatter
means something only with the detail it was taken at**: the demo's dev API
puts both into every `measure` and `state` (`scatter.detail`,
`scatter.scale`, `scatter.triangles`), and its `scatter` key sets it.

### How it runs

- The table's copies are in **cells**. A run is the copies of one kind in
  one cell, and one choice is made for a run from the distance to its box.
  Where the viewer is nearer than a cell's side, a choice is made for each
  copy.
- Cells are gone through when the viewer has moved half a metre, the view
  has zoomed, or the detail has changed. Blocks of eight cells a side whose
  largest copy would be smaller than anything drawn are passed over whole,
  which is most of a forest that reaches four kilometres.
- A run keeps what it has while its size is within 12% of the size it was
  chosen at, so a run on a boundary does not flicker.
- A larger share keeps every copy a smaller one kept: copies do not change
  places as a share changes.
- At most 24,000 entities are spawned in a frame, the nearest first; the
  rest wait a frame.

Walking fifty metres through Jungle Ruins at Medium on an RTX 4090: no
frame over 3 ms, none counted as a stall.

## The file

A `.scatter` file, little-endian:

| Bytes | What |
| --- | --- |
| 8 | `BRTSCAT2` |
| 4 | the side of a cell, in metres (f32) |
| 4 + 4 + 4 | kinds, runs, copies (u32 each) |
| a kind | the length of its name (u16), the name (UTF-8), the radius of its bounding sphere as modelled (f32, metres), its levels (u16), and for each level, finest first: the length of its mesh's name (u16), the name, its triangles (u32) |
| 20 a run | cell x and z (i32 each), its kind, its first copy and its copies (u32 each) |
| 32 a copy | position (f32 x 3), rotation as a quaternion x, y, z, w (f32 x 4), scale (f32) |

A copy's cell is its x and z over the cell's side, rounded down. The
prototypes are the named meshes of a glTF file; a level names one.

## What it is not

- **Bevy has no way to draw a copy without an entity.** That bounds how
  many copies are in the world at once (`most_entities`), and the main
  thread's share of a frame grows with them: 1.3 ms at 28 thousand entities,
  6 ms at 320 thousand, on a desktop CPU.
- **No impostors.** A far tree is still a mesh, of some thousands of
  triangles at its coarsest; the rule pays for it by drawing fewer of them,
  so a forest thins with distance where it should close. An impostor (a
  picture of the tree on a few triangles) or cells merged into one mesh each
  is what a forest to the horizon wants, and neither is here.
- **Levels change at once.** There is no cross-fade between two levels of a
  run; Bevy's `VisibilityRange` would give one at the cost of both levels in
  the world.
- **Nothing sways.**

## Making the files: Jungle Ruins

Intel's scene is 8,674,676 copies of 53 meshes in USD point instancers, over
a terrain four kilometres across (the forests reach eight). It was made for
path tracing: a tree is a third of a million triangles, and there are no
levels of detail.

The pack carries **all of the copies**, in eleven tables (277 MB), and
every mesh with its levels made by one rule, the same for each
(`scripts/jungle-ruins/`):

| Script | What it does |
| --- | --- |
| `jungle_dump.py` | Reads every point instancer once (in Blender, for USD) and keeps the copies as arrays. |
| `jungle_prototypes.py` | For each mesh the instancers name, level 0 is the mesh as modelled. Each level after it has a third of the triangles of the one before (edge collapse; where a leaf card cannot go below its two triangles, cards are dropped and the rest enlarged). No level drops more than half the cards. A level of more than 150 thousand triangles is not kept (Bevy holds every mesh of a file in GPU memory, and a tree as modelled is one only a camera inside its crown would call for). Textures are scaled to 2048 pixels for a mesh over four metres and 1024 for the rest. |
| `jungle_tables.py` | Sorts every copy into cells. The one number it chooses is the side of a cell: four times the middle copy's bounding radius, as a power of two from 4 to 32 metres. |
| `fix_glb.py` | Puts right what Blender's exporter writes for leaves (a cut-out written as blended, translucency written as glass, everything double-sided). |
| `jungle_scene.py`, `extract_jungle.py` | The ground, the pyramid and the banyan; and the list of what the library holds. |

Measured on an RTX 4090 at 1600x900, offscreen, clear sky, from the authored
view ("The ruins", a 37 degree lens, where the rule asks for most) and from
the top of the pyramid:

| Detail | The ruins | From the top | Triangles, entities (the ruins) |
| --- | --- | --- | --- |
| Low | 357 fps | 379 fps | 7.5 million, 28 thousand (scale 0.64) |
| Medium | 290 fps | 330 fps | 19.5 million, 57 thousand (scale 0.64) |
| High | 158 fps | 303 fps | 43 million, 111 thousand (scale 0.64) |
| Ultra | 68 fps | 166 fps | 112 million, 317 thousand (scale 0.64) |

Rain at Medium: 242. GPU memory 3.0 to 3.7 GB.

The test machines, 12 December, at 1600x900 in a window, frames a second at "The
ruins" (and from the top of the pyramid):

| GPU | Low | Medium | High | Ultra |
| --- | --- | --- | --- | --- |
| AMD BC-250, RADV | 92 (98) | 65 (93) | 41 (77) | 20 (50) |
| RTX 3050 Ti, Vulkan | 57 (67) | 40 (58) | 21 (44) | |
| RTX 3050 Ti, DX12 | 38 (39) | 29 (37) | 18 (32) | |
| Apple A18 Pro, Metal | 23 (25) | 14 (20) | 8 (14) | |
| Iris Xe, Vulkan | 21 (22) | 14 (18) | 6, and the demo quit | |

What they say:

- **The rule draws the same thing everywhere.** At Low every machine has
  16,169 copies and 7,468,961 triangles at "The ruins"; no frame was counted
  as a stall on any of them, and each waits on its GPU (the main thread is 3
  to 9 ms).
- **On the two smallest GPUs the rule does not reach what costs.** From the
  top at Low the A18 Pro draws 3.0 million triangles where "The ruins" has
  7.5, and gains two frames a second (the Iris Xe: one). What the frame goes
  to there is not the triangles and copies this rule decides. It was
  measured the same day: pixels. A quarter of them is worth 37% on the A18
  Pro and 38% on the Iris Xe, shadows and ambient occlusion 12 to 27% each,
  and Sponza, which has no plants, is the slower scene on both. A small GPU
  wants fewer pixels before it wants fewer plants
  ([remaining-work.md](remaining-work.md), J15).
- **Where to start is not a matter of whose memory the GPU uses.** The demo
  starts at Low on a GPU that shares the system's memory. The BC-250 is one
  and holds 60 at Medium; the A18 Pro and the Iris Xe are two more and hold
  30 at nothing.
- **Iris Xe at High**: 6 frames a second, four stalls, a frame of 347 ms,
  and then the demo quit with no line in its log.

The pack's first pass (11 December) chose 100 thousand copies and their
meshes by hand, from the authored view alone: 57 million triangles whatever
the GPU, 100 frames a second on the RTX 4090, and 9 on an RTX 3050 Ti, 16 on
an AMD BC-250, 6 on an Apple A18 Pro, 4 on Iris Xe, each of them waiting on
its GPU. That is what this replaced.
