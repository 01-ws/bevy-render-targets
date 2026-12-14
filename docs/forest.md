# The Forest

The Forest is the demo for terrain, plants and wind
(`assets/packs/forest`, `--scene forest`): a valley closed by wooded ridges,
with a clearing, a stream that comes down off a hill and a pond it ends in.
It has no scene file. Everything in it is made by the engine while it runs,
from its manifest:

| What | Made by | From |
| --- | --- | --- |
| The ground | `bevy_terrain` ([terrain.md](terrain.md)) | `[terrain]`, six `[[terrain.layer]]`, eight `[[terrain.shape]]` |
| Spruces, broadleaved trees, grass | `bevy_vegetation` ([vegetation.md](vegetation.md)) | three `[[species]]` |
| Boulders | `bevy_terrain`'s rocks | one `[[rock]]` |
| Where each grows | `bevy_render_scatter`'s growth rules ([scatter.md](scatter.md)) | six `[[growth]]` |
| The stream and the pond | `bevy_water2` ([water.md](water.md)) | two `[[water]]`, two `[[spring]]` |
| The wind | The weather ([weather.md](weather.md)) | the Weather menu |

What comes from outside is the look of the surfaces: ten materials from
[ambientCG](https://ambientcg.com) (CC0 1.0), the forest floor, moss, rock,
earth, gravel, two barks, two leaf sets and a sheet of grass blades.
`scripts/forest/make_forest.py` downloads them, checks each against its size
and SHA-256, and makes the textures in `textures/` at a smaller size; the
pack's [`ATTRIBUTION.md`](../assets/packs/forest/ATTRIBUTION.md) names them.
There is no code in the demo for the Forest.

Distances are metres. North is -Z and west is -X; the clearing is at
(-2, 52) at a height of -1.1 m.

## What is in it

| Station | What is there | What it shows |
| --- | --- | --- |
| The ground | 300 m square, a height every 0.5 m: hills from noise, three larger hills laid by hand, a rim of ridges 22 m high round the edge | Ground with height; chunks whose detail follows the distance; six layers laid by slope and by the shapes' marks, blended by their height maps; no texture repeats |
| The forest | Spruces 24 m tall and broadleaved trees of 19 m, four and three variants, with young spruces under them, on the floor and the moss and off the path, the stream and the clearing | Trees grown from their branching, their levels of detail, cut-out leaves near and far, their shadows, their shade on the floor |
| The clearing | A flat 20 m across, grass from edge to edge | Grass by the tens of thousands, in the sun |
| The stream | A bed 2.6 m wide from a spring on the hill to the north-west, 0.7 m deep, down to the pond | Water let in at the source that finds its way down: it reaches the ford in about 90 seconds and is let out where the stream meets the pond. Gravel on its bed, earth on its banks |
| The pond | A hollow 26 m across, water 1.8 m over its floor | Level water that mirrors the trees round it, with a soft shore |
| The path | A track 2.2 m wide from the south edge, through the clearing, over the stream at a ford, up to the west | Earth worn level across, plants kept off it |
| The boulders | On the rock and here and there on the floor, 0.4 to 1.8 m across, leaning with the slope | Stones made by noise, set into the ground |

The growth rules place 62,319 copies; the scatter crate's rule decides
from the camera which of them are drawn, and at what level.

## Cameras

| Camera | Where |
| --- | --- |
| The clearing | At the south-east edge of the clearing, over its grass. Where the demo opens |
| Over the valley | High over the south-east, over the crowns, across the clearing to the hills |
| The pond | On the pond's south-east bank, its far side mirrored in it |
| The ford | Beside the path where it crosses the stream |
| Under the spruces | On the hillside under the spruces, up towards the source |

## What it does not show

The open items are in [remaining-work.md](remaining-work.md) ("The Forest:
where it stands"). Plain to see here:

- **The floor under the canopy is grey.** The crowns take the sky's light
  off it; nothing puts back the green light the leaves send down.
- **The grass under the trees is lit as in the open.** The canopy's shade
  is the ground's alone.
- **The stream is pale under the trees.** Water that fills has no mirror,
  and it reflects the open sky's light where the canopy is over it.
- **The edge of the world.** Past the terrain's 300 m the view meets the
  sky's own ground, a pale band at the horizon from the high camera.
- **A dry ford at first.** The stream is let in at its source when the
  scene opens; the ford's camera shows a dry bed for the first minute and
  a half.
