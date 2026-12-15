> Internal developer doc: this describes part of the internal test ground (`assets/packs/proving-ground`), available only with the demo's `--debug` flag (or `BRT_DEBUG=1`) and in internal automation. It is not shipped to players.

# The Range

Most scenes a renderer is shown on stand still. An upscaler is judged on
what moves, and frame generation on nothing else. The Range is made for
that: things that move at
speeds one can name, in front of things that show what the movement did to
them.

It is not a demo of its own. It is one of the three yards
of the Proving Ground (`assets/packs/proving-ground`,
`--scene proving-ground`; the others are the Gallery,
[gallery.md](gallery.md), 36 m to its right, and the liquids,
[liquids.md](liquids.md), 40 m to its left; the main menu lists the Proving
Ground only with `--debug`, and it opens by name at any time). It
is made by one script, `scripts/range/make_range.py`: every mesh, the five
textures and the one animation. Nothing in it is modelled by hand or comes
from anywhere else, and the script writes the same file every time. In the
pack ([packs.md](../packs.md)) it is one glTF file, `range.glb`, marked
`animated`, which Bevy's own animation player plays
([animation.md](../animation.md)). There is no code in the demo for it.

## What is in it

Everything comes back to where it began in twelve seconds, and the clip
repeats.

| Station | What moves | What it is for |
| --- | --- | --- |
| Carts | Three carts carry a test chart across the view at 1, 4 and 16 m/s, and turn at once at each end | Ghosting and smear on a textured thing that moves; what the turn does to what was gathered before it |
| Chain link | A fence of cut-out wire with the carts passing behind it | What is uncovered behind a cut-out, tile by tile |
| Posts | Five posts, 50, 20, 10, 5 and 2 mm wide, with the fast cart passing behind | Thin things in front of movement: which post goes missing, which leaves a trail |
| Wires | Five wires against the sky, 20 down to 1 mm | Lines thinner than a pixel, with nothing behind them |
| On the wall | A fan at two turns a second, a spoked wheel at a turn in four seconds, a disc with the chart on it at a turn a second | Movement that is a turn: the motion is different at every point of the thing |
| Pendulum | A ball on a 12 mm rod, three seconds to and fro | A thin thing that speeds up and slows down, and its shadow |
| Lights in the dark | In a black box, a bar of light going to and fro at 3 m/s and five small lights on a circle | Bright small things on black: trails, and what bloom makes of them |
| Glass | A pane sliding at 2 m/s in front of a chart that is still | A thing that moves and is not in the depth buffer: it has no motion vector, and what is behind it has |
| Sparks | Ninety-six small glowing shapes thrown up and falling | The same, many and small. They are blended, as particles are |
| Flag | A skinned strip on eight joints | Movement that is in the vertices, not in the thing's place |
| The chart | A star of 36 spokes, bars and checks down to one texel, slanted lines one and two texels wide, writing from 56 points to 10, eight flat colours | What sharpness and what moiré a filter leaves |

Signs by each say what it is. The floor is a one-metre grid with lines
every ten centimetres.

Its cameras, by the names the demo knows them by (a name it does not know
leaves the view where it was). They are the first nine of the Proving
Ground's twenty-two, numbers 0 to 8; the Gallery's eleven follow, then the
liquids' two:

| Camera | What it sees |
| --- | --- |
| The range | All of it |
| Along the front | The view itself moves: along the front of the range and back, looking at its middle, 24 seconds there and back |
| Carts | The three carts |
| Behind the fence | The chain link, with the carts passing behind it |
| Posts and wires | The five posts, and the wires against the sky |
| On the wall | The fan, the wheel and the disc |
| Lights in the dark | Into the dark box |
| Glass and sparks | The sliding pane and the sparks |
| The flag | The flag |

## A picture of a known moment

Two pictures of a moving scene show two moments unless something sees to
it. `demo.screenshot` takes `clip_seconds` ([dev-api.md](../dev-api.md)).
The scene's animation is put there, a number of frames go by that are each
a sixtieth of a second long whatever the machine took over them, and then
the picture is taken. What moved in those frames moved the same way in
every run, so what each upscaler gathered over them can be laid side by
side.

```
python scripts/dev-api.py camera Carts
python scripts/dev-api.py set upscaler=fsr31 quality=performance
python scripts/dev-api.py screenshot fsr31.png --clip 3.8
```

`--clip 3.8` is a picture at 4.8 seconds into the clip (sixty frames on),
where the three carts stand clear of each other. Use
`settle until_stable=false frames=30` in this scene: a picture that never
stops changing is never "stable".

What is the same in two such pictures is where everything is, and how
bright it is. For the frames of a replayed picture the exposure is held at
what auto exposure was heading for, which is the picture a player has once
it has settled. Left running, auto exposure is still on its way from the
last view (the test machines' first pairs were a stop apart). Switched off, the
picture is brighter or darker than any a player sees, and an upscaler
judges by the level it is given. What is not
the same: the anti-aliasing jitter is at another place in its sequence, so
detail finer than a pixel (the chart's two-texel bars at a distance)
differs between two runs of the same settings. Clouds drift with the clock
too; `set clouds=off` for a comparison.

## What it showed the first time

RTX 4090, Vulkan, 1600x900, offscreen, the "Carts" camera, quality
Performance, the moment above:

| Upscaler | Frames a second | The chart on the 16 m/s cart |
| --- | --- | --- |
| Off | 471 | Sharp; moiré in the finest bars |
| FSR 1 | 448 | Soft all over, as a spatial filter at half the pixels is |
| FSR 3.1 | 423 | The star and the writing hold; the finest checks break up |
| XeSS | 437 | A faint second outline of the panel and its legs behind the cart, and combs in the bars |

The XeSS outline was the first fault the Range found, and part of it was
what this workspace handed XeSS: no exposure. Every other upscaler was set
to find the exposure itself and XeSS was not, and what it leaves behind a
moving thing grows with the level of the colour it is given. It is told the
exposure the picture is shown at now; the outline is very faint at sixty
frames a second and not there to see at a few hundred, and what is left is
XeSS's own ([xess.md](../xess.md), "Exposure"). The test machines' pictures show the same
outline with XeSS on the RTX 3050 Ti under Vulkan and DirectX 12 and on the
Iris Xe, and none with DLSS or FSR 3.1 anywhere. DLSS did not run in the
development build offscreen, so it is not in the table.

## What the test machines saw (12 December)

It comes up whole on Metal (A18 Pro) and RADV (BC-250), every station
there, "Along the front" coherent.

| Machine | What |
| --- | --- |
| BC-250, RADV | 127 frames a second with no upscaler at "Carts", 113 with FSR 3.1. FSR 3.1 at Performance: the chart on the 16 m/s cart soft with a faint second outline and combs in its bars, the carts smeared; behind the fence the wire turns to a comb and the thin posts are lost (with no upscaler all five posts hold). No trails from the lights. |
| A18 Pro, Metal | Everything at the display's 60, so only the 1% low tells them apart: 53 with no upscaler, 54 with MetalFX at Performance, 45 at Quality; FSR 3.1 at Quality is the outlier at 29 (56 frames a second). MetalFX leaves no trails behind the lights. No second outline with FSR 3.1 at this chart size, only detail gone. |

So the second outline is not XeSS's alone: FSR 3.1 leaves one on RADV,
where it is the WGSL port, and none on the RTX 4090. Neither machine has
frame generation, so what a cart's turn does to it is not known yet.

## What it is not

- **There is no number from this scene yet.** Its pictures are compared by
  eye. The moment being the same in each is what a number needs (the
  difference from the picture with no upscaler, station by station); taking
  it is not built. The numbers there are come from the upscalers' own tests
  of what moves, which are this scene's carts, view and flag, and a morphed
  mesh, reduced to one panel on a wall: a thing, the view, a skin and a morph
  target, each with every upscaler ([remaining-work.md](../remaining-work.md),
  "What comes first").
- **The sparks are not a particle system.** Bevy has none. They are
  blended shapes on baked paths, which is what a particle is to an
  upscaler, but they are not spawned, do not collide and are few.
- **No character.** The flag is the only skinned thing, and the Proving
  Ground has no figure.
- **No tour of its own.** `BRT_BENCH_MOTION=tour` goes through the pack's
  manifest cameras; the Range has no camera path made for it.
- **Nothing here is lit by the lights in the box**: an emissive surface
  lights nothing without ray-traced lighting.
- **The clip cannot be stopped or slowed from the menus.** A replayed
  picture is the only control over it.

## Changing it

Edit `scripts/range/make_range.py` and run it:

```
python scripts/range/make_range.py assets/packs/proving-ground/range.glb
```

It needs numpy and Pillow. A station is a few lines: a mesh from the
script's boxes, discs and quads, a node, and a row of positions or turns for
every sixtieth of a second of the twelve.
