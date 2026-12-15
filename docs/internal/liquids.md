> Internal developer doc: this describes part of the internal test ground (`assets/packs/proving-ground`), available only with the demo's `--debug` flag (or `BRT_DEBUG=1`) and in internal automation. It is not shipped to players.

# The liquids

The third yard of the Proving Ground (`assets/packs/proving-ground`,
`--scene proving-ground`), 40 m to the left of the range
([range.md](range.md)). It has sixteen shallow pools in two rows of eight, one
for each liquid the water crate has ([water.md](../water.md#liquids)), from clear
water to lava. A ball goes round each pool on a path of its own and stirs the
liquid, so each liquid shows how it answers something moving through it.

It is made by one script, `scripts/liquids/make_liquids.py`:

```
python scripts/liquids/make_liquids.py assets/packs/proving-ground
python scripts/liquids/make_liquids.py --manifest
```

The first command writes `liquids.glb`, which holds the floor, the basins (pale
sand, or dark rock for the hot and dark liquids), a sign naming each pool, and
the sixteen balls with one animation of 24 seconds that repeats. Each ball's
path is the sum of two slow waves each way, at whole turns of the loop, so the
path is the same on every run and comes back to where it began. The second
command prints the manifest's part of the yard: one `[[water]]` sheet per
basin, with `liquid` set and `reflect = false` (sixteen mirrors would draw the
scene sixteen more times). This goes into the pack beside `[[float]] node =
"LiquidBall"` with `stirs = 0.9`, which makes the balls stir what they are in.
There is no code in the demo for the yard. The water, the balls' animation and
the stirring are the engine's own.

The script needs numpy and Pillow, and writes the same file every time. The
yard's layout constants (`YARD`, `POOL`, `APART`, `ROWS_APART`, `LEVEL`) are
in the script. If you change one, run both commands again.

## What each pool shows

| Row | Pools, left to right |
| --- | --- |
| Front (z = -4) | water, ocean, emerald, diamond, swamp, poison, lava, tar |
| Back (z = -8.5) | oil, blood, mud, acid, molten metal, glacial, hot spring, mercury |

What the ball does in each:

- **Water and its family** (water, ocean, emerald, diamond, glacial, hot
  spring, acid, poison): rings spread from the ball and fade, quickly in thin
  water and less in poison, which is thicker.
- **Oil and tar:** the surface folds or swells slowly, and the ball pushes a
  furrow with a low bank that closes up behind it over 3.5 seconds (oil) or
  5.5 seconds (tar). Oil's rainbow film is stirred along the trail.
- **Mud:** a furrow among the lumps that relaxes over 7 seconds, darker where
  the mud under the top was turned up.
- **Lava:** the crust opens around the ball and glows along its way, then
  heals over 5 seconds. The slag is pushed aside into a bank.
- **Blood:** a sluggish wake that is darker for 4 seconds.

How long a trail holds is the liquid's `trail` setting. How fast it closes and
how far rings spread go with its `viscosity` (water.md).

## Cameras

| Camera | What it sees |
| --- | --- |
| The liquids | Both rows from in front and above |
| The liquids, low | Low over the lava and the tar, with the rows behind: the forms and their outlines |

These are the last two of the Proving Ground's cameras, after the range's and
the gallery's.

## What it costs

There are sixteen sheets without mirrors. The liquids that have a form
(lava, tar, oil, mud, blood, molten metal) have a finer mesh, 36 cells across
a 3 m pool, and their shaders do more per pixel. Plain water takes its usual
path. The pack's `[needs] gpu_memory_mib` was not measured again for this yard.
The yard adds one small file of about a quarter of a megabyte and no textures
other than its signs.
