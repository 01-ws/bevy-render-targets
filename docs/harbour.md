# The Harbour

The Harbour is the water demo (`assets/packs/harbour`, `--scene harbour`): a
beach, a stone pier, a jetty on piles and a basin on the land, on water the
engine computes while it runs ([water.md](water.md)). Nothing of the water
is in the scene file, and nothing of it was recorded.

The scene is made by one script, `scripts/harbour/make_harbour.py`: every
mesh, and the launch's course. Its sand, stone, wood, rock and rust are
materials from [ambientCG](https://ambientcg.com) (CC0 1.0), which the
script downloads, checks and puts into the file at a smaller size; the pack's
[`ATTRIBUTION.md`](../assets/packs/harbour/ATTRIBUTION.md) names them. The
banded posts and the gauges are measures, and the script draws them. The
sand, the rock and the rust are laid so that they do not repeat
(`bevy_textures`, asked for by `textured` in the manifest) and are drawn
larger with distance, so that the beach has shapes from the air; the stone
and the planks, which have courses to keep, by a wander in brightness alone. In the
pack ([packs.md](packs.md)) the scene is one glTF file, `harbour.glb`, and
the water, what floats and the springs are lines of the manifest. There is
no code in the demo for it.

Distances are metres. The land is towards +Z and the sea towards -Z; the
sea's level is y = 0.

## What is in it

| Station | What is there | What it shows |
| --- | --- | --- |
| The sea | One sheet, 400 m by 340 m and endless past that, with a swell 0.7 m from trough to crest whose longest wave is 16 m, running to the land and a little across it | Waves that move the surface; foam on the sharpest crests and behind them; the sun's glint; the scene mirrored |
| The shore | A beach that goes under the water at a slope of 1 in 8, and rocks where the water meets it | The waves easing as the water gets shallow, the edge of the water going in and out, lace foam along it, the sand showing through, bright lines on the shallow bed |
| The gauge | A board on the pier's side at z = -6, marked every 10 cm from 1.25 m under the level to 1.75 m over it, with a red line at the level | The height of the swell, read off |
| The posts | Three posts in open water at x = -3, banded red and white every 25 cm | The same from the side, and foam where the water meets them |
| What floats | Four buoys, five crates, three barrels, a raft on barrels, a rowing boat and a 10 m pontoon | Each sits on the surface that is drawn and leans with it. The pontoon is long and heavy: it lies across the short waves and follows the long ones late |
| The launch | A motor launch going round two buoys off the jetty's end at 5.8 m/s, once in 12 seconds | A thing under way on the swell: its course is the scene file's animation, its height and lean are the water's. It leaves rings, a wake and churned foam |
| The basin | A stone basin on the land, 18 m by 14 m, with an upper pool, a weir with a notch, a lower pool and a drain. Two crates and a barrel stand on the lower floor. A second gauge is on its wall | Water that fills: a pipe runs for 40 seconds of every 100 at 6 cubic metres a second. The upper pool fills, the water goes over the weir through the notch and falls, runs across the lower floor, and rises until the crates and the barrel float. Then the drain opens and it empties |

Fly under the surface anywhere: the view goes into the water's colour and
the surface is seen from beneath.

## Cameras

| Camera | Where |
| --- | --- |
| The harbour | From the land, over the beach: the jetty to the left, the pier to the right. Where the demo opens |
| The shore | At the water's edge, along it |
| Under the jetty | Beside the jetty, low: the piles and the crates in front of them |
| The gauge | In front of the board on the pier |
| The posts | Along the three banded posts |
| Boat and raft | From the jetty's end |
| From the pier | From the pier's end, back along the harbour, over the launch's course |
| The pontoon | Beside the pontoon |
| The basin | Over the basin from the land side: the pipe at the far left, the drain at the near right |
| Over the weir | In the lower pool, towards the notch |
| Out on the water | Round the launch's course, looking in |
| The wake | Over the course from the pier's end |

## What it does not show

The limits are the water's ([water.md](water.md), "What it does not do
yet"). Here they are plain to see: the pier does not shelter the water
behind it, the beach stays dry where a wave has been, and the launch's wake
tilts the light but does not rock the buoys.

## Making it

```
python scripts/harbour/make_harbour.py assets/packs/harbour/harbour.glb
```

It needs Python 3 with `numpy` and `Pillow`, and the network the first time:
the five ambientCG archives (about 40 MB) are kept in `target/ambientcg`, or
in the folder given as a second argument. Each is held against the size and
SHA-256 written in the script. The script writes the same file every time.
