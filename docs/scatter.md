# Scatter

`bevy_render_scatter` ([crate](../crates/bevy_render_scatter)) draws a
scene's scatter: a forest, grass, moss, anything that is a few meshes many
times. It takes the scene's placement whole, every copy its author put
down, and decides as the game runs what of it to draw, from where the camera
is. Nothing is chosen for a camera or a GPU when the files are made.

It draws nothing itself. Each copy that is drawn is an ordinary entity with
a `Mesh3d` and a material (a glTF file's `StandardMaterial`, or any material
the game makes its parts with), and Bevy does the rest: it draws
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
    prototypes: Some(asset_server.load("trees.glb")),
});
```

## Where the copies come from

- **A file.** A `.scatter` table (below) holds every copy the scene's author
  put down, and the named meshes of a glTF file are its kinds, each with its
  levels of detail.
- **Growth.** A `GrowthRule` says how a kind grows: how many to a square
  metre at most, how far apart, how large, how far it leans, how much it
  lies with the ground, and the radius it keeps clear round itself. `grow`
  places the copies of every rule over an area, asking the game for each
  place how high the ground is, which way it faces, and how well the kind
  does there (0 on a path, 1 in a clearing). Rules are grown largest
  footprint first, and a copy with a footprint keeps every later one out of
  it: no tree grows in another's trunk. The same seed places the same
  copies on every machine. `ScatterTable::from_copies` makes the table.
- **Parts made in code.** `ScatterParts<M>` gives each kind its levels as
  meshes and materials of any material `M`, in place of a glTF file
  (`ScatterMaterialPlugin<M>` adds the systems for it). Plants from
  `bevy_vegetation` come this way, drawn with its swaying material
  ([vegetation.md](vegetation.md)); a pack says where they grow with
  `[[growth]]` ([packs.md](packs.md)).

Either way the rule below decides what is drawn.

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

### Drawn whole within the author's distance

A kind can carry the distance within which its author drew every copy
(`Kind::whole_within`): Unreal's cull distance of a landscape grass variety
or a foliage type, written by the Unreal pack builder (0 in Unreal, never
culled, is infinity). Within it every copy is drawn, however small, at the
finest of its levels its size can show (else its coarsest): the share and
the least size do not apply (`ScatterDetail::whole`). The rule above thins
small things by design, and the Unreal levels' grass (2 clumps a square metre), the
pebbles of a path (8 a square metre, 758 triangles each) and a market's
barrels came out sparse or gone at Medium where Unreal draws them all.
Beyond the distance the rule decides as for any kind.

What the kinds drawn whole come to is still held to `most_triangles` and
`most_entities`: the budget is shared out fairly between them (a kind that
needs less than an equal share keeps all of its distance, the rest share
what is left), so one heavy kind without coarser levels (a converted
level's pines, 40,000 triangles each) is drawn whole over less of its
distance and cannot take the grass with it. Where all scatters together are
still over, the distances shorten with the rule's scale.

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

Walking fifty metres at Medium through a converted scene of 8.67 million
copies (below) on an RTX 4090: no frame over 3 ms, none counted as a stall.

## The file

A `.scatter` file, little-endian:

| Bytes | What |
| --- | --- |
| 8 | `BRTSCAT3` (a `BRTSCAT2` file, which has no "whole within", is still read) |
| 4 | the side of a cell, in metres (f32) |
| 4 + 4 + 4 | kinds, runs, copies (u32 each) |
| a kind | the length of its name (u16), the name (UTF-8), the radius of its bounding sphere as modelled (f32, metres), the distance it is drawn whole within (f32, metres; 0 none, infinity everywhere), its levels (u16), and for each level, finest first: the length of its mesh's name (u16), the name, its triangles (u32) |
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
- **Swaying is the material's.** A copy sways if its material does:
  `bevy_vegetation`'s plants do, a glTF file's meshes do not.

## Measured

The numbers here were taken on a converted scene of 8,674,676 copies of 53
meshes over a terrain four kilometres across: Intel's Jungle Ruins, made for
path tracing (a tree a third of a million triangles, no levels of detail),
with every mesh given its levels by one rule, a third of the triangles at
each step. The scene was dropped on 13 December; what they say of the crate
stands.

On an RTX 4090 at 1600x900, offscreen, clear sky, from the scene's authored
view (a 37 degree lens, where the rule asks for most) and from high over
it:

| Detail | The authored view | From high | Triangles, entities (the authored view) |
| --- | --- | --- | --- |
| Low | 357 fps | 379 fps | 7.5 million, 28 thousand (scale 0.64) |
| Medium | 290 fps | 330 fps | 19.5 million, 57 thousand (scale 0.64) |
| High | 158 fps | 303 fps | 43 million, 111 thousand (scale 0.64) |
| Ultra | 68 fps | 166 fps | 112 million, 317 thousand (scale 0.64) |

Rain at Medium: 242. GPU memory 3.0 to 3.7 GB.

The test machines, 12 December, at 1600x900 in a window, frames a second at
the authored view (and from high over it):

| GPU | Low | Medium | High | Ultra |
| --- | --- | --- | --- | --- |
| AMD BC-250, RADV | 92 (98) | 65 (93) | 41 (77) | 20 (50) |
| RTX 3050 Ti, Vulkan | 57 (67) | 40 (58) | 21 (44) | |
| RTX 3050 Ti, DX12 | 38 (39) | 29 (37) | 18 (32) | |
| Apple A18 Pro, Metal | 23 (25) | 14 (20) | 8 (14) | |
| Iris Xe, Vulkan | 21 (22) | 14 (18) | 6, and the demo quit | |

What they say:

- **The rule draws the same thing everywhere.** At Low every machine has
  16,169 copies and 7,468,961 triangles at the authored view; no frame was counted
  as a stall on any of them, and each waits on its GPU (the main thread is 3
  to 9 ms).
- **On the two smallest GPUs the rule does not reach what costs.** From
  high at Low the A18 Pro draws 3.0 million triangles where the authored view
  has 7.5, and gains two frames a second (the Iris Xe: one). What the frame goes
  to there is not the triangles and copies this rule decides. It was
  measured the same day: pixels. A quarter of them is worth 37% on the A18
  Pro and 38% on the Iris Xe, shadows and ambient occlusion 12 to 27% each,
  and a scene with no plants at all was the slower one on both. A small GPU
  wants fewer pixels before it wants fewer plants.
- **Where to start is not a matter of whose memory the GPU uses.** The demo
  starts at Low on a GPU that shares the system's memory. The BC-250 is one
  and holds 60 at Medium; the A18 Pro and the Iris Xe are two more and hold
  30 at nothing.
- **Iris Xe at High**: 6 frames a second, four stalls, a frame of 347 ms,
  and then the demo quit with no line in its log.
