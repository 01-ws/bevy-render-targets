# Terrain

`bevy_terrain2` ([crate](../crates/bevy_terrain2)) makes ground while the game
runs: a heightfield from noise with shapes laid over it by hand, drawn in
chunks whose detail follows the distance, under a material of layers that
each lie where a rule puts them. A pack asks for it with `[terrain]`
([packs.md](packs.md)).

Distances are metres and Y is up. A terrain is not turned or scaled.

## The shape

The heights are worked out once, on a grid (`spacing`, 0.5 m by default),
when the terrain is added. A 300 m square is 601 by 601 heights.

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
clearing is not. A pack's comes from its trees as they are placed.

## Rocks

`rocks::boulder` makes a boulder: a sphere made lumpy by noise in three
sizes, flatter than it is wide, a third of it under the ground. A pack
grows them with `[[rock]]`, in many sizes, by a growth rule.

## Imported ground

Ground made elsewhere (an Unreal landscape, exported through Blender) comes
in whole: `Terrain::imported` (`ImportedGround`) holds a heightmap and one
weight image per layer in place of the shape and the layers' rules.

- **The heightmap** is one channel, 8 or 16 bits (a 16-bit greyscale PNG
  keeps a landscape's relief without steps). Its first row is at the least
  Z and its first column at the least X; `height_range` gives the metres
  its least and greatest values stand for, and `size` the metres from its
  first column (row) to its last. Its grid is the heightfield's: one height
  a pixel, centred on the terrain's entity like a shaped one.
- **The weights** are one image a layer, in the layers' order, over the same
  area at any resolution: the first channel is the weight, resampled to the
  heightfield and shared out to sum to one. Where no layer has any, the
  first lies.
- **The layers' textures** are as for shaped ground, in `jpg` or `png`. A
  layer of an exported landscape is baked as one repeat of its material
  (tint and all) at its own `metres`, so the ground keeps its textures'
  full detail near and far.
- **Laid as authored.** Unless the pack's `[terrain] textured` says
  otherwise, imported ground has no cells, no wander and no sizes that grow
  with distance: its textures repeat at the authored `metres` near and far,
  as the engine it came from draws them. Before 2026-12-14 it had shaped
  ground's laying, which past 12 m drew the Beach House's sand two to four
  times larger than authored.

The images are kept on the CPU only: the ground is worked out from them
once they have loaded, and the chunks, the weights, growth and water read
that heightfield as they read a shaped one. Imported ground has no marks,
so `avoid` in a growth rule keeps off nothing. A pack says this with
`[terrain] heightmap` and each layer's `weights` ([`packs.md`](packs.md)).

## What it is not

- **One heightfield.** No holes, no caves, no overhangs.
- **Made once.** Changing a shape remakes the whole field; nothing is dug
  or built on while the game runs.
- **No light from the canopy.** The shade takes light away; nothing puts
  back what leaves send down, bounced and through them.
- **Past its edge, nothing.** The view beyond the terrain meets the sky's
  own ground at the horizon.

18 tests cover the noise, the shapes, the stream's falling bed, the marks,
the layers' weights, the chunks and the levels, and imported ground: its
heightfield's place and heights, a 16-bit heightmap's numbers, and weights
shared out from per-layer images.
