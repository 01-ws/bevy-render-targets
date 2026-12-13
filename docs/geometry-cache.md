# Geometry caches

`bevy_render_geometry_cache` ([crate](../crates/bevy_render_geometry_cache))
plays a mesh that is a different mesh every frame: the surface of a fluid
simulation, a baked collapse. Bevy animates a mesh by its bones or its morph
targets, which leave it the mesh it was; it has nothing for one whose
vertices and triangles change in number from frame to frame. This is that,
and only that: everything about how the mesh is drawn is Bevy's.

```rust
use bevy::prelude::*;
use bevy_render_geometry_cache::{GeometryCachePlayer, GeometryCachePlugin};

app.add_plugins(GeometryCachePlugin);
commands.spawn((
    GeometryCachePlayer::new(asset_server.load("flood.geocache")),
    MeshMaterial3d(materials.add(StandardMaterial::default())),
));
```

The player's entity gets a `Mesh3d` whose mesh is replaced as the frames go
by. Any material draws it; it casts and takes shadows like any mesh. Each
vertex carries how fast it was moving as a vertex colour, from
`GeometryCachePlayer::slow` to `fast`, which `StandardMaterial` multiplies
into its base colour: fast water is white water.

Normals are not stored. They are worked out when a frame is decoded, from
its triangles, and then each is taken twice towards its neighbours'. A cut
has fewer and larger triangles than the simulation had, which fold where
its surface curved, and a smoothed normal shades the fold as the curve.

A frame is decoded on a worker thread while the one before it is shown.
Where decoding is slower than the cache's rate, frames are skipped and the
motion keeps its speed.

## The file

A `.geocache` is made once, offline, from an Alembic cache
(`scripts/convert_geometry_cache.py`, which runs inside Blender):

```
blender -b --factory-startup --python scripts/convert_geometry_cache.py -- \
    in.abc out.geocache <cell_metres> <step_frames> [unit_metres]
```

It is small because it is not what the simulation wrote:

- vertices that share a cell of a grid (`cell_metres`) become one;
- positions are sixteen bits a coordinate, counted across the frame's own
  bounds;
- normals are not stored: they are worked out from the triangles when a
  frame is decoded;
- velocity is one byte, its length;
- indices are stored as differences, and each frame is a zlib stream.

Little-endian:

| Bytes | What |
| --- | --- |
| 8 | `BRTGEOC1` |
| 4 + 4 | frames (u32), frames a second (f32) |
| 24 | the bounds of all frames: min and max (f32 x 3 each), metres, Y up |
| 4 | the speed, in metres a second, that a speed byte of 255 stands for (f32) |
| 44 a frame | offset (u64), length (u32), vertices (u32), triangles (u32), the frame's min and max (f32 x 3 each) |
| the blocks | each the zlib of: positions (u16 x 3 a vertex), speeds (u8 a vertex), indices (u32 x 3 a triangle, each the zigzag of its difference from the one before) |

## Sponza's Flood

Intel's flood add-on is a simulation of water bursting into the court: one
Alembic file of 5.5 GB, 145 samples at 48 a second, a mesh that grows from
18 thousand to 2.07 million triangles.

| Cut | Grid | Most triangles in a frame | Size |
| --- | --- | --- | --- |
| Intel's Alembic | none | 2,069,962 | 5,513 MB |
| As the pack plays it | 4 cm | 1,081,555 | 592 MB |
| A smaller one, for small GPUs | 8 cm | 456,961 | 227 MB |

On an RTX 4090 at 1600x900 Sponza runs at 342 frames a second without it and
at 280 to 330 with the 4 cm cut playing. Converting takes two minutes.

It is drawn with `bevy_render_water`'s white water material
([water.md](water.md), "White water"): clear, tinted water, and white foam
where its surface is broken and it is moving fast.

## What it does not do yet

- **The whole file is read into memory** when the layer is first shown
  (592 MB for the flood). It should be read a frame at a time from disk.
- **Frames are not blended.** At a slow speed the motion steps from one
  simulated frame to the next.
- **The cut is not hosted.** No `[[source]]` brings it; it is put into the
  pack's folder by hand (`packs/sponza/flood/flood.geocache`), and where it
  is missing the layer says "not installed".
- **It is a surface and nothing else.** There is no spray or mist, and
  thrown water is as thick as the simulation's mesh makes it: close up, the
  first burst is blobs where a film would have drops and spray.
- **Nothing in the scene answers it.** The floor does not get wet behind
  the water and nothing is carried by it.
