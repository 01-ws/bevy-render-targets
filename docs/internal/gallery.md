> Internal developer doc: this describes part of the internal test ground (`assets/packs/proving-ground`), available only with the demo's `--debug` flag (or `BRT_DEBUG=1`) and in internal automation. It is not shipped to players.

# The Gallery

The scenes this workspace is shown on are places. A place has the surfaces
it happens to have, and a renderer has more: lacquer, brushed metal, glass
of four kinds, a floor with depth in it, marks laid on a wall. The Gallery is
made for those: surfaces side by side, each next to the same thing
without it.

It is not a demo of its own. It is one of the three yards
of the Proving Ground (`assets/packs/proving-ground`,
`--scene proving-ground`). The Range is about the origin. The manifest moves
the Gallery whole, 36 m to the Range's right and 8 m back, against the same
wall. It is made by one script, `scripts/gallery/make_gallery.py`, as the
Range is ([range.md](range.md)): every mesh, the textures, the decals' images
and the cobbles' height map. In the pack it is `gallery.glb`. Its lamps, its
decals and what six of its materials have beyond a scene file are in the
pack's manifest, and `bevy_render_targets` makes them
([packs.md](../packs.md), "The manifest"). There is no code in the demo for it.

It opens by day. A metal is the colour of what it reflects, and at night
there is nothing to reflect: in its first version, which opened at night,
gold and copper were black balls with a spark on them. Its lamps are for the
night (N in the demo): by day the sky outshines every one of them.

## What is in it

| Station | What is there | What it is for |
| --- | --- | --- |
| Roughness | Five red balls, from 0.05 to 1 | A highlight from a point to nothing |
| Metal | Gold, copper, steel, aluminium, iron | What a metal reflects, in its own colour |
| Lacquer | Two colours, each with a clear coat and without | A second, sharp highlight over a rough one (`KHR_materials_clearcoat`) |
| Brushed metal | Four balls, anisotropy 0, 0.5, 1, and 1 turned a quarter | A highlight drawn out across the brushing (`KHR_materials_anisotropy`) |
| Glass | Four balls of index 1, 1.33, 1.5 and 2.4 and a pane, two of them coloured through their depth, before a chart | Refraction, and colour by thickness |
| Glow | Four bars, each four times as bright as the last, in a black recess | Bloom, and what an emissive thing does and does not light |
| Cobbles | Two slabs with the same stones, one with a height map | Depth in a flat surface (parallax mapping) |
| Decals | An arrow, a number, a crack and two stains, on plaster and on concrete | Marks laid on what is there, on a wall and on a floor |
| Cut-outs and panes | A chain-link panel; four tinted panes one behind the other | Alpha that is cut; and glass that tints: each pane multiplies what is behind it, so two darken more than one and none is "in front" |
| Paper screen | A sheet with bars and a lamp behind it | Light, and shadow, through a thin thing |

Four area lights hang over the benches (one warm, one cool), a spot is on
the decals and one on the cut-outs, and a point light is behind the paper.

Each station has a camera of its name, and "The gallery" sees all of it.
They are the last eleven of the Proving Ground's twenty cameras, numbers 9 to
19, after the Range's nine.

## What it showed the first time (12 December 2026, RTX 4090, Vulkan)

It came up whole on the first run: every station, every lamp, every decal
the right way up and the right way round. Right by eye: roughness, the
metals, the glass against its chart, the decals on wall and floor, the
fence's shadow, the panes, and, once Bevy was told the paper receives
shadows through it, the bars' shadow on the paper. That last one is at night
only: by day, which is how the scene opens, the paper is a flat sheet with
no shadow on it and no light through it (the test machines' pictures on the RTX
3050 Ti and the BC-250, 12 December: its columns differ by 0.28 of 255). The
lamp behind it is nothing against daylight. Open.

Changed after a first look at it: the panes were plainly blended,
under which the one in front is most of what is seen, and are filters now
(`blend = "multiply"` in the manifest: a scene file cannot say it); and the
scene opens by day, for the metals.

Wrong, or not judged:

- **Brushed metal was broken, and it was Bevy, twice.** Every ball with
  anisotropy above 0 was hard patches of black and white. Bevy works out
  the brushing's direction only in a build with one of its optional
  features, and not at all on a camera with a normal prepass, which
  ambient occlusion gives every camera here; it lights by that direction
  regardless (CHALLENGES.md, P22). Both are patched: the balls have the
  rings and arcs of highlight brushed metal has. Area lights do not draw
  the highlight out (Bevy's do not know anisotropy); lamps and the sky do.
- **The glow bars were all white.** Bevy shows what a thing emits as it
  is, whatever the camera's exposure, so one is white and sixty-four is
  white. The bars are a twentieth of white times 1, 4, 16 and 64 now: a dim
  one, a grey one, one nearly white and one over white, which blooms.
- **The cobbles' depth is not judged.** The slab with the height map and
  the one without look alike from the cameras there are.
- **Lacquer is hard to tell from bare**: the lamps' reflections fall
  outside the view from the bench's camera.
- **Not on the test machines yet**: Metal, RADV, DX12, the small GPUs.

## Changing it

```
python scripts/gallery/make_gallery.py assets/packs/proving-ground
```

It needs numpy and Pillow, and writes the same files every time. The lamps
and the decals are in `pack.toml` and need no script.
