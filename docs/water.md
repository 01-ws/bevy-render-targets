# Water

`bevy_water2` ([crate](../crates/bevy_water2)) is water for a Bevy game: a
sheet that lies level or carries a swell, eases its waves over a shore, takes
rings and wakes from what moves in it, and can fill a space from a spring. It
is library code. It depends on Bevy alone, and the demo uses nothing of it a
game could not.

```rust
use bevy::{core_pipeline::prepass::DepthPrepass, prelude::*};
use bevy_water2::{Floats, Stirs, Water, WaterPlugin, WaterViewer};

App::new()
    .add_plugins((DefaultPlugins, WaterPlugin))
    .add_systems(Startup, |mut commands: Commands| {
        commands.spawn((Camera3d::default(), DepthPrepass, WaterViewer));
        // A sea: waves 0.7 m high, the longest 16 m, running to +Z.
        commands.spawn((
            Water {
                size: Vec2::new(400.0, 340.0),
                swell: 0.7,
                swell_length: 16.0,
                swell_towards: Vec2::Y,
                shore: true,
                endless: true,
                ..default()
            },
            Transform::from_xyz(0.0, 0.0, 0.0), // its level is where it is
        ));
        // Something that rides it and leaves rings.
        commands.spawn((Floats::default(), Stirs::default(), Transform::default()));
    })
    .run();
```

Change a field of `Water` and the water follows; move its entity and it
rises or falls.

## How it looks

| Field | Default | What it is |
| --- | --- | --- |
| `color`, `clarity` | dark green, 1.2 m | What deep water looks like, and how far one sees into it |
| `waves`, `wave_length` | 0.35, 1.6 m | How rough the ripples are (0 a mirror, 1 rough), and the size of the larger ones |
| `foam` | 0.5 | How much foam of every kind, 0 to 1. 0.5 and over is all the foam the water makes; under it every kind is thinner |
| `edge_foam`, `edge_foam_depth` | 0.8, 0.1 m | How much foam lies where the water meets something, and how far under the surface that something has to come for it to show |
| `shore_foam` | 1.0 | How much foam a shore's waves leave (with `shore`): where a wave is as high as the water is deep, and the wash up a beach and back |
| `reflect`, `reflection` | on, 1.0 | The mirror ([below](#what-the-surface-does)), and how much of its picture shows |
| `swell`, `swell_length`, `swell_towards`, `chop` | 0, 12 m, +X, 0.7 | The swell |
| `shore`, `endless` | off, off | The ground under it is read; it goes on to the horizon |

The defaults draw the water as it was before `reflection`, `edge_foam`,
`edge_foam_depth` and `shore_foam` were there, but for the edge foam's lapping
(2026-12-14): the line where the water meets something was a fixed band 10 cm
deep that did not move.

A level sheet with no `shore` has no bed to read, and the foam where it meets
something is then the edge foam alone: wherever the scene's geometry comes
within `edge_foam_depth` of the surface. A sheet laid just over a large flat
ground (a sea at 3.2 m over a beach at 3.1 m) is a band of foam over all of
that ground; give it `edge_foam = 0` or a smaller `edge_foam_depth`, or a
`shore`, whose wash takes the place of the edge foam in the shallows.

The Proving Ground's liquids yard ([liquids.md](liquids.md)) has a level
sheet of each liquid, stirred by a ball that moves through it.

## What the surface does

| Part | What it does | How |
| --- | --- | --- |
| Swell | With `swell` over 0 the surface moves: waves that run with `swell_towards`, sharp at the crest and wide in the trough. | A sum of eight waves, each of a length and a heading of its own (Gerstner's wave: water in a wave goes round in a circle). The five longest move the sheet's vertices; the three shortest tilt its shading only. The sheet's mesh has five cells to the shortest wave that moves it, 400 cells a side at most. `chop` is how sharp the crests are; the sum is held under the point where a crest would fold. |
| Height for the game | `WaterLevel::at(point)` tells the surface's height and normal there, and how deep the water is. | The same sum, on the CPU, on the shader's clock. A wave carries water sideways, so the answer first finds the water that is over the point. What is told is what is drawn: a test holds the two together. |
| Floating | Anything with `Floats` is set on the surface and leans with it. `lag` makes it heavy; `keel` lets it sit on the ground where the water is too shallow. | The surface is read under its four corners and its middle, across `size`: a long hull spans the short waves that toss a cork. |
| Shore | With `shore` the waves lose height where the water is shallow, run a little way up a beach and back, and leave foam where they do. | The plugin reads the ground under the sheet into a grid of heights (the `Bed`): the scene's meshes, looked at from straight above, on the CPU. A game that knows its ground puts its own `Bed` and `BedGiven` on the sheet, and nothing is read (a pond on a pack's terrain takes its bed from the terrain's heights). A wave eases from the depth of a quarter of its length to 35% of its height at the shore. The shader and the game read the same grid. |
| Horizon | With `endless` the sheet has no far edge. | A skirt of triangles from the sheet's edge to 40 km out. The swell moves the sheet within its `size`; the skirt is level. |
| Ripples and flow | Two layers of ripples, carried along by `flow`. Still water still drifts. | One tiling texture of slopes, made at start-up from a sum of waves, read twice at two scales and speeds, in world space. |
| Depth | The bed shows through at the edge and gives way to the water's own colour as more water is in the way. | The camera's depth prepass says how far behind the surface the bed is. That distance is the thickness Bevy's own transmission bends and absorbs through, and the water's `color`, lit like a matt surface, takes over with it. What is seen through the water is bent as by 60 cm of it at most, and less towards the edges of the picture: Bevy reads the bent place out of the frame's own picture, and past its edge there is nothing to read. |
| Edge | The water has no line where it meets a beach or a wall: its last few centimetres give way to the ground as it is without water. | Where the water in front of a pixel is under 3.5 cm deep (more far off, where that is less than a pixel) the pixel goes over to the picture Bevy keeps of the scene before anything see-through is drawn. Foam, glint and mirror go with it. |
| Foam | Where the water meets something (`edge_foam` of it, within `edge_foam_depth` of the surface); in streaks on a current; on a crest that is about to break and behind it for two seconds; where a wave is as high as the water is deep; along a shore, a line of new foam as a wave comes in and lace left behind as it goes out; where filling water runs fast or falls; and where something has churned it. | Each of those is an amount of new foam or of foam that is left. New foam is a closed white mass with a lumpy top; as it ages it is lace, the films between bubbles, and then clumps where films met. It is drawn from one tiling texture made at start-up (`foam.rs`): the lace of bubbles of three sizes, the lumps of closed foam, and slow patches that make it lie in rags. Each channel is spread evenly over its range, so the share of the surface whitened is the amount asked for. It is read twice, at two sizes, one turned against the other. A crest's edge is torn by the same texture, and whitecaps come in groups. Thick foam is matt white and a little brighter than a matt surface; lace has the water's colour in it. The foam where the water meets something laps: the depth it reaches breathes between 80% and 120% of `edge_foam_depth` over a few seconds, and its amount varies by 15% either way with the ripples, so the line round a post moves and is not painted on. `shore_foam` scales the foam a shore's waves leave. |
| Rings and wakes | Anything with `Stirs` leaves rings where it moves through the water or bobs in it; a `Splash` message leaves one. A boat under way leaves a wake and churned foam. | A sheet keeps its last 32 rings. Each is a few waves behind a front that widens at 1.1 m/s for 7 seconds. The wake's V is what the rings left along a course make together. |
| Rain | Rings that widen and die, as many as `rain` says. | Drawn in the shader, a drop to a cell of a grid at a time. |
| The mirror | The scene above the water, upside down in it. | A second camera under the water, where the viewer's reflection would stand, draws the scene into a picture half the view's size. Its near plane is the water's level, so nothing under the water is in it. It does not see the water itself: the water is drawn on its own render layer (`WaterLayer`, 9 unless the app says otherwise), which the `WaterViewer` is given and the mirror is not. Seen from below, the water's underside would cover all the mirror is there to show. Where the viewer has Bevy's atmosphere, so does the mirror, and the sky is in the picture; so are the clouds, where they are on a layer the viewer sees. `Water::reflect` is the switch. `reflection` (0 to 1) is how much of the picture shows: under 1 the sky's light makes up the rest, as with no mirror. The swell tilts the picture as a ripple does. |
| Light in the water | Bright lines on a shallow bed, and a glow in the top of a wave that stands between the eye and a low sun. | The lines are where two readings of the ripple texture agree, laid where the sun's light came through the surface, and fade with depth. The glow is the water's own colour, added where the swell is high and the view is towards the sun. |
| Under the water | From below, the surface is a window overhead and a mirror of the deep around it, and the view fades into the water's colour. | The surface is drawn from both sides. A `WaterViewer` camera that is under a surface gets `Underwater` and a `DistanceFog` in the water's colour, which takes the view away within 2.5 times `clarity`; the fog it had comes back when it surfaces. |
| Light on it | The sun's glint, shadows on the water, fog, the sky's light. | It is `StandardMaterial` with an extension: the renderer's own. |

## Water that fills

Put `Fills` on a `Water` and the sheet is not level at all. Its entity's
height is its brim: the highest the water can stand. The plugin reads the
ground under it as for a shore, and keeps, cell by cell, how much water
stands there and where it is going.

```rust
commands.spawn((
    Water { size: Vec2::new(18.4, 14.4), ..default() },
    Fills { cell: 0.1, from: None }, // cells of 10 cm, dry at the start
    Transform::from_xyz(-37.0, 5.2, 42.0),
));
// Six cubic metres a second, let in where the entity is. Under 0, a drain.
commands.spawn((Spring { rate: 6.0, radius: 0.6 }, Transform::from_xyz(-44.3, 3.7, 37.0)));
```

| What | How |
| --- | --- |
| It runs, pools and spills | Each cell passes water to its four neighbours through a pipe as deep as the water that can get over the higher of the two grounds (the "virtual pipes" model of shallow water). Water speeds up downhill, sloshes, comes to rest level, and goes over a sill when it has filled what is behind it. No water is made or lost but at a spring. |
| It is drawn as it is | The grid goes to the shader as a texture every frame: the height of the surface, the depth, and the speed. The sheet's mesh has a point to a cell. Ripples are carried the way the water runs in each cell. Foam comes where it runs fast or falls. |
| The game can ask | `WaterLevel` answers from the same grid, and says there is no water over dry ground. A crate with `Floats` and a `keel` stands on the floor until the water lifts it. |
| It costs the CPU | A step is a pass over the grid. For a basin of 184 by 144 cells, and for a court of 320 by 175, at 60 frames a second a frame takes one or two steps, and never more than eight. Each sheet uploads its grid, four floats a cell, every frame. |

What it is: a height of water over each cell of the ground. It cannot
overturn, splash, or pass under something, and a gap narrower than a cell is
shut to it. A wall that is higher than the brim and has floor under it is not
seen as a wall: set the brim over the walls that are to hold the water.

## White water

Water that is not a sheet (a simulated flood played from a
[geometry cache](geometry-cache.md), a fall) has a material of its own,
`white_water(tint, foam_from, foam_to)`: Bevy's `StandardMaterial` again,
clear and glossy with `tint` in it, and white foam where the water is full
of air.

Where that is, is the whole of it. Foam is not simply where the water is
fast (the speed is in the alpha of the mesh's vertex colour, where a
geometry cache puts it): in a burst nearly all of the water is fast, and all
of it white and matt reads as milk. So:

| What | How |
| --- | --- |
| Foam where the surface is broken | Spray, crests and the edges of sheets bend tightly, and that is where air gets in. How tightly the surface bends is taken in the shader, from how far the normal turns across a pixel over how far the surface goes across it. Foam begins at a bend of 12 cm radius and is full at 3 cm. Broken water that is slow (under `foam_from`) stays clear. |
| White water, not a white surface | Fast water is churned through with air even where it is smooth. About four parts in ten of it are foam, in patches the size of a hand with clear water between them (three sizes of noise, falling slowly). |
| Foam that is bubbles | Its normal is tilted by a two-centimetre grain and its white varies with it, where a pixel is smaller than the grain; it lets a little light through. |
| Clear water that glitters | Small ripples tilt the clear surface, more the faster it goes, so the sun's highlights break up. |

What it is not: there is no spray in the air, only a surface. Clear water
in the sun shows the floor behind it and not the water behind it (Bevy's
transmission does not see other transmissive surfaces), so a deep mound of
it reads grey-green where it should be dark. And the noise stays where it
is in the world while the water goes through it.

## Liquids

A sheet is water by default, and every part of its look is a setting. A
`Liquid` (`liquid.rs`) is a preset of all of them: `Liquid::Lava.water()` is a
sheet of lava, `Liquid::Tar.pour(&mut water)` turns a sheet into tar and keeps
its size, flow, swell and shore. In a pack, `liquid = "lava"` does the same,
and any key the sheet also gives wins over the preset's.

The settings follow what a liquid physically does:

| Setting | What it is |
|---|---|
| `color`, `clarity` | The body: the colour light takes on in it, and how far one sees into it. An emerald lake is clear water tinted green; diamond blue is clearer and blue-cyan; lava and tar are opaque. |
| `shallow_color` | A depth grade: the water's own colour goes from this in the shallows to `color` over `clarity` of depth. |
| `silt` | Fine matter hanging in it, 0 to 1: its colour shows through even a little of it, milky, and the sun's lines on the bed fade. |
| `roughness`, `ior` | The surface between the ripples: glassy (tar, 0.02) to matt (lava, 0.55), and how much it reflects head on (water's 1.33 is 2%; 1.6 is more). Past 0.1 roughness blurs the mirror picture. |
| `metallic` | A metal reflects most light head on, in its own colour, and has no body colour (mercury 1, molten metal 0.5). |
| `viscosity` | How thick it is, 0 to 1. A wave is damped as the square of its wave number, so the short waves of the swell and the fine ripples die; the swell runs slower (0.4 of its speed at 1), rings and rain move it less, and bubbles rise slowly. The swell that `WaterLevel` reports is the same. |
| `foam_color` | Poison froths green, blood pink. |
| `glow`, `temperature`, `glow_color` | Light it gives off, in nits through the camera's exposure, as an emissive surface's light is. With a `temperature` its colour is a blackbody's (the fire's fit): the middles of cracks at that temperature, yellow, and their edges cooler, dull red, with the light falling off as a high power of the heat. Without one, the light is `glow_color`. For scale, a blackbody at 1400 K is about 2,400 nits; the lava preset is given 30,000 so that it reads by day. |
| `sheen` | A thin film (oil): bands of colour that the liquid swirls and that change with the angle. |
| `form`, `relief`, `relief_size`, `relief_speed` | The shape of the surface: see Forms below. |
| `trail` | How long the trail a stirring thing leaves holds, in seconds: see below. |

### Layers

What floats on the liquid, from the bottom up:

1. **The liquid.** It glows (`glow`), and a cooler skin forms on it in streaks
   that it carries.
2. **The crust** (`crust`, `crust_size`, `crust_color`): plates about scattered
   points, with outlines pulled out of shape and ragged edges. They drift with
   the flow and wander slowly on their own. `crust` is how much of the surface
   they cover: near 1 they are plates with thin glowing cracks, and fine seams
   cross them; near 0.4 they are rafts with liquid between (scum on a swamp).
   Waves pull the cracks open, more gathers along a bank, and a bubble that
   bursts breaks the crust and shows the hot liquid under it. The plate's edge
   stays warm for a few centimetres in.
3. **Slag** (`slag`, `slag_size`, `slag_color`): lumpy, mottled islands that sit
   over the crust and the liquid, drift slower than either, break up where the
   surface is strained, and do not glow. Lava has crust and slag; molten metal
   has slag only.
4. **A rim** (`rim`, `rim_color`): a ragged band where the liquid meets
   something, `rim` metres out. Blood congeals there, tar thickens, a hot
   spring leaves a mineral crust. It needs the depth prepass.

### Forms: the shape of the surface

A liquid's surface is more than water's ripples. `form` chooses the shape it
takes, a height field that moves the sheet's vertices, so its outline shows
against what is behind it. Its shading comes from the same field: the hollows
are darker, out of the sky's light, and the crests are glossier.

| `form` | What it is | Used by |
|---|---|---|
| `ripples` | Water's ripples in the shading, and the swell. It takes no other path and costs nothing more. | The water family |
| `lumps` | Soft lumps on lumps, nearly still, swelling and settling slowly | `mud` |
| `swells` | Broad, smooth, heavy swells, very slow | `tar`, `molten_metal` |
| `folds` | The surface warped about itself as the flow turns it, with ridges where it is pushed together | `oil` |
| `ropes` | Ropy folds across the flow (pahoehoe), bowed downstream, over broad upwellings | `lava` |
| `still` | Nearly still, a little slow motion | `blood` |

`relief` is how high the form stands, crest over hollow, in metres.
`relief_size` is how wide one of its features is. `relief_speed` is how fast
it changes (1 as its kind has it, times `pace`). The flow carries the form.
The mesh is made fine enough for the form: six cells to a feature, at most 400
along a side. The crust's plates and the slag stand over the liquid, and
their edges are bevelled in the shading, so the plates sit higher than the
glowing cracks between them. `WaterLevel` and `Floats` do not know the form:
they answer for the swell, and the form is centimetres.

### Things moving through it

Anything with `Stirs` leaves rings on any liquid. A thick liquid also holds a
trail (`trail`, in seconds, 0 to 7). The liquid is pushed aside where the
thing went, into a low bank beside its way, and closes up over that time.
The trail feeds the form and the layers as well as the shading:

- tar and oil fold up behind the thing, and oil's film is stirred along the
  trail;
- mud keeps a furrow;
- lava's crust opens and glows along the way, then heals, and its slag is
  pushed into the bank;
- blood is darker where it was stirred.

The trail is as wide as the widest thing that has stirred that sheet.
`Wanders` moves an entity round a smooth path that is the same on every run
(by its `seed`), within `reach` of where it started. It makes a stirring stick
for a showcase or a test. The Proving Ground's liquids yard
([liquids.md](liquids.md)) puts a ball in every pool.

### What it does on its own

- **Bubbles** (`bubbles`, `bubble_size`): in cells of four bubble widths, a
  bubble at a time rises as a growing dome, bursts into a ring and a little
  froth in `foam_color`, and is gone. A thick liquid's bubbles take up to three
  times as long. Through a crust they leave a hole that glows.
- **Shimmer** (`shimmer`): hot air wavers what is seen of the surface, on the
  real clock: the crust and its cracks swim a little. It does not bend what is
  behind the pool. That would be a distortion pass.

### Presets

| `liquid` | What it is |
|---|---|
| `water` | Today's water (`Water::default()`). A sheet without `liquid` is this. |
| `ocean` | Deep blue, clearer, rougher, more foam. |
| `emerald` | A clear lake tinted green. |
| `diamond` | Very clear water, vivid blue-cyan. |
| `swamp` | Murky brown-green, scum rafts, marsh gas. |
| `poison` | Toxic green, cloudy, syrupy, faintly glowing, bubbling, green froth, a hint of sheen. |
| `lava` | A glowing melt at 1450 K, dark crust plates with glowing cracks and seams, grey slag islands, slow heavy waves, bursting blisters, shimmer. No mirror. |
| `tar` | Near black, very glossy, as thick as lava, slow bubbles a metre wide, a thickened rim. |
| `oil` | Black-brown, glossy, a rainbow film, runnier than tar. |
| `blood` | Dark red, nearly opaque, thick, wet, darker and congealed at its edges. |
| `mud` | Brown, opaque, thick, silty, a few slow bubbles. |
| `acid` | Bright yellow-green, faintly glowing, fizzing, foaming. |
| `molten_metal` | 1900 K, bright, half metal, slag islands, shimmer. |
| `glacial` | Milky turquoise meltwater: silt, pale shallows. |
| `hot_spring` | Clear blue, pale shallows, an ochre mineral rim, a little gas and shimmer. |
| `mercury` | A liquid mirror. |

`cargo run -p bevy_water2 --example liquids` shows every preset in a pool of
its own (the left and right arrows go from pool to pool). Add `-- --shot
<folder>` to write a picture of the rows and one of each pool, then
close.

### Embers, steam and smoke

Particles are not the water crate's: it does not depend on the effects crate.
A pack puts an `[[effect]]` beside its `[[water]]` for them. Two are written for
the presets, in `crates/bevy_render_vfx/effects/`, for a 6 m pool:
`lava_embers.effect.json` (glowing embers that rise and stretch, and a little
smoke) and `hot_spring_steam.effect.json`. Copy the file into the pack and
place it at the pool's middle, at its surface:

```toml
[[water]]
centre = [12.0, 0.4, -6.0]
size = [6.0, 6.0]
liquid = "lava"
flow = [0.08, 0.03]

[[effect]]
file = "fx/lava_embers.effect.json"
position = [12.0, 0.4, -6.0]
```

A light over lava in the colour of its glow is the game's to add.
`bevy_water2::liquid::blackbody(kelvin)` gives that colour.

## What it costs

The mirror draws the scene again, with a second set of the sun's shadow
cascades, and the surface is lit twice (the water and its body). A test scene
(since removed) on an RTX 4090 at 1600x900: 342 frames a second dry, 205
under level water.

A scene with a swell on a 400 by 400 cell sheet, the shore's bed, the
mirror, 32 rings and a basin filling: 230 frames a second on the same GPU
at 1600x900 under Vulkan, in a development build. The bed of its 400 m sheet
is 1024 by 871 cells, read once when the scene has arrived.

## What it does not do yet

- **Liquids are shading.** A crust, slag and bubbles are drawn: nothing can
  stand on a plate, nothing floats differently on tar, and `WaterLevel` does
  not know about crust. A dome rises in shading only; the surface does not.
- **No heat haze over a pool.** Shimmer wavers the pool's own surface; what
  is seen across it is not bent. That would be a distortion pass over the
  frame.
- **The rim and the edge's foam go by depth, not by distance.** Where the
  bank is a sheer wall the band is as wide as the water is shallow before it,
  and the meniscus is a colour band; the surface does not curve up.
- **No floating debris.** Leaves and twigs are not a layer yet. Scum is the
  crust with other settings. Ice, snow and slush are solids and are another
  system (remaining-work.md).
- **A form does not cast shadows on itself.** Its hollows are darkened, as a
  cavity is, but the sun does not shade one lump from the next.
- **The trail lasts at most 7 seconds,** and a sheet keeps 32 places where
  things were. Many stirrers in one sheet shorten the trail each leaves.
- **Waves do not know the land.** The swell eases by the depth under it and
  nothing else: a pier does not shelter the water behind it, and a wave does
  not bend round a headland or break as a tube. The run-up on a beach is the
  wave's own height, not a wash that travels.
- **An endless sheet is flat far out.** Past its `size` the surface is level
  and only shaded as waves. The game is told heights within its `size` only.
- **Foam has no memory.** How much there is at a place comes from what the
  waves are doing now and did in the last two seconds. It is not carried,
  gathered or left by anything else: no windrows, and no foam that drifts
  into a corner and stays.
- **Rings are shading.** They tilt the light and carry foam; they do not
  move the surface, and what floats does not feel them.
- **Nothing gets wet.** A column standing in water is dry above the line,
  and a beach does not darken where a wave has been. The water's own edge
  is soft; the sand beside it is as dry as the dune.
- **Nothing is pushed.** What floats takes its height and its lean from the
  water. The current does not carry it and a wave does not move it along.
- **Light under the water is plain.** A camera below the surface sees fog
  and the surface from beneath; there are no bright lines on the bed and no
  shafts of light down there.
- **One viewer.** The mirror and the underwater fog are for one
  `WaterViewer`. Water that fills has no mirror: it has no one level.
- **Another camera that is to see water needs the water's layer.** The
  `WaterViewer` is given it; any other camera is the app's to give it.
- **The mirror shows the sky only under Bevy's atmosphere.** With a sky of
  another kind, the reflection of the sky is the sky's light, as on any
  glossy surface.
- **The bed is read on the CPU, on the frame it is due.** A scene of some
  millions of triangles under a sheet with a shore stalls that frame.
- **Without a depth prepass** the water is everywhere as deep as its
  `clarity`.
- **It leaves no sampler to spare.** The surface uses the sixteenth and
  last sampler a fragment shader has on Metal. A camera or a material
  setting that adds one more to `StandardMaterial` will not draw it there.

Where it has run: on an RTX 4090 under Vulkan. The level sheet of the
version before this one ran on every backend in the
[support matrix](support_matrix.md); this version, with its vertex shader
and its ground texture, is in testing there.

## In a pack

A pack's manifest can say where there is water, what floats on it and where
it is let in ([`packs.md`](packs.md)):

```toml
# A sea.
[[water]]
centre = [0.0, 0.0, -140.0]   # x, the height of its level, z
size = [400.0, 340.0]
color = [0.06, 0.26, 0.32]
clarity = 5.0
swell = 0.7                   # metres, trough to crest
swell_length = 16.0
swell_towards = [0.3, 1.0]
chop = 0.75
shore = true
endless = true
# How it looks (each optional; these are the defaults).
foam = 0.5
reflection = 1.0
edge_foam = 0.8
edge_foam_depth = 0.1         # metres
shore_foam = 1.0
wave_length = 1.6             # metres, the larger ripples

# A node of the scene file that rides it, by the start of its name.
[[float]]
node = "Launch"
size = [1.9, 5.6]
lag = 0.12
stirs = 1.0

# A pool of lava: the preset, a little hotter, with smaller plates of crust.
[[water]]
centre = [12.0, 0.4, -6.0]
size = [6.0, 6.0]
liquid = "lava"               # see Liquids above; any key below wins over it
temperature = 1500.0          # kelvin
crust_size = 0.9              # metres
flow = [0.08, 0.03]

# Water that fills, and the spring that fills it for 40 of every 100 seconds.
[[water]]
centre = [-37.0, 5.2, 42.0]   # its height is its brim
size = [18.4, 14.4]
fills = true
cell = 0.1

[[spring]]
position = [-44.3, 3.7, 37.0]
rate = 6.0                    # cubic metres a second; under 0 it drains
every = 100.0
from = 2.0
until = 42.0
```

A sheet or a spring with `layer = "..."` belongs to that layer and comes and
goes with it. A level sheet can rise when it appears (`rise_from`,
`rise_seconds`).

In the demo the water takes the weather's rain, and the mirror is left out
on a GPU that runs the pack with reduced textures. A sheet's `reflect = false`
leaves it out everywhere; `reflect = true` asks for it, and a GPU that runs the
pack with reduced textures still goes without. The Scene menu's **WATER**
section and the dev API's `demo.water` ([`dev-api.md`](dev-api.md)) change
every sheet of the shown scene that does not fill, while it runs.
