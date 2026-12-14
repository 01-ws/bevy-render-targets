# Terrain

`bevy_terrain` ([crate](../crates/bevy_terrain)) makes ground while the game
runs: a heightfield from noise with shapes laid over it by hand, drawn in
chunks whose detail follows the distance, under a material of layers that
each lie where a rule puts them. The Forest is made with it
([forest.md](forest.md)); a pack asks for it with `[terrain]`
([packs.md](packs.md)).

Distances are metres and Y is up. A terrain is not turned or scaled.

## The shape

The heights are worked out once, on a grid (`spacing`, 0.5 m by default),
when the terrain is added. The Forest's 300 m square is 601 by 601 heights.

- **Noise.** Gradient noise summed over octaves (`roughness` says how much
  each finer octave adds), part of it ridged (`ridges`), its input pushed
  about by more noise (`warp`) so the hills are not round. `relief` is how
  far it lifts and lowers the ground either way, `feature` how wide its
  largest hills are. The same `seed` gives the same ground everywhere.
- **Shapes,** laid over the noise in a fixed order, whatever order they are
  listed in, so that each later kind can rely on the one before:
  1. hills and hollows (`hill`, a height under 0 is a hollow);
  2. a rim of higher ground along the edge (`rim`), to close the view;
  3. paths (`path`), made nearly level across;
  4. flats (`flat`), at a height or at the ground's own, eased in over
     `edge`;
  5. streams (`stream`), last: a bed cut along the course, with banks
     either side. Its floor only ever falls from the source down, whatever
     the ground does, so water let in at the source runs the whole way.
- **Marks.** A shape may leave a mark where it lies (`"bed"`, `"bank"`,
  `"path"`, `"clearing"`, `"pond"`): a hill where it is more than half its
  height, a flat within its radius, a stream's bed and its banks apart. Up
  to eight marks. Layers lie on them, growth rules keep off them, and the
  game can ask for them.

`TerrainMap` holds the heights, the marks and each layer's weight;
`TerrainGround` answers for a world point: how high, which way the ground
faces, what lies there.

## The layers

Up to eight, each with a colour map, a normal map and a data map (red
roughness, green height, blue occlusion). The first lies wherever no other
does. Each of the others lies by its rule, eased in at its edges:

| Rule | Where |
| --- | --- |
| `slope` | Between two slopes, in degrees (rock on what is steep) |
| `height` | Between two heights |
| `patches`, `patch_metres` | In patches of noise of that size |
| `marks` | Where a shape left one of these marks, whatever else |
| `strength` | How strongly, against the others |

The weights are kept in two RGBA textures, four layers each, at the grid's
spacing. At a pixel the two strongest layers are read. Each is laid by
`bevy_textures` (cells against the repeat, larger sizes with distance, a
wander in brightness), and the two are blended by their own height maps:
where they are near even, the one whose height map is higher shows. Stones
stand out of moss and moss fills between them, where a plain blend would
fade one into the other. `blend` is how wide that band is.

The layers' textures are made into texture arrays with every mip level once
they have loaded; one sampler reads all of them. The weights and the shade
are read texel by texel, with no sampler: Metal allows sixteen to a shader,
and Bevy's own material uses most of them. The ground's normals are written
in the normal prepass too, so that ambient occlusion and everything else
that reads the prepass sees the laid normals and not the flat mesh.

## Detail

The ground is drawn in square chunks (`chunk`, 32 m by default), each at
one of four levels: the full grid, then every second height, and so on. A
chunk takes the coarsest level whose cells are no more than
`TerrainDetail::pixels` (8) across on the screen of the `TerrainViewer`
camera. A skirt hangs from each chunk's edge, so a crack between two levels
shows ground, not sky.

## Shade

`TerrainShade` says how much of the sky each place on the ground sees: a
grid of values from 0 to 1. `TerrainShade::of_crowns` makes one from discs
of crown: each keeps a share of the sky off what is under its middle, less
towards its edge, and crowns over each other shade more. The ground's ambient light and the
sky it reflects are less by it, on top of screen-space ambient occlusion:
under a forest the floor is darker where the crowns are thick, and the
clearing is not. The Forest's comes from its trees as they are placed.

## Rocks

`rocks::boulder` makes a boulder: a sphere made lumpy by noise in three
sizes, flatter than it is wide, a third of it under the ground. The Forest
grows four of them, in many sizes, by a growth rule.

## What it is not

- **One heightfield.** No holes, no caves, no overhangs.
- **Made once.** Changing a shape remakes the whole field; nothing is dug
  or built on while the game runs.
- **No light from the canopy.** The shade takes light away; nothing puts
  back what leaves send down, bounced and through them.
- **Past its edge, nothing.** The view beyond the terrain meets the sky's
  own ground at the horizon.

14 tests cover the noise, the shapes, the stream's falling bed, the marks,
the layers' weights, the chunks and the levels.
