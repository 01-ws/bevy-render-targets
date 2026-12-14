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

The [Harbour](harbour.md) is the demo that shows all of it. Sponza's
**High water** layer is a level sheet, and its **Flood** layer is water that
fills.

## What the surface does

| Part | What it does | How |
| --- | --- | --- |
| Swell | With `swell` over 0 the surface moves: waves that run with `swell_towards`, sharp at the crest and wide in the trough. | A sum of eight waves, each of a length and a heading of its own (Gerstner's wave: water in a wave goes round in a circle). The five longest move the sheet's vertices; the three shortest tilt its shading only. The sheet's mesh has five cells to the shortest wave that moves it, 400 cells a side at most. `chop` is how sharp the crests are; the sum is held under the point where a crest would fold. |
| Height for the game | `WaterLevel::at(point)` tells the surface's height and normal there, and how deep the water is. | The same sum, on the CPU, on the shader's clock. A wave carries water sideways, so the answer first finds the water that is over the point. What is told is what is drawn: a test holds the two together. |
| Floating | Anything with `Floats` is set on the surface and leans with it. `lag` makes it heavy; `keel` lets it sit on the ground where the water is too shallow. | The surface is read under its four corners and its middle, across `size`: a long hull spans the short waves that toss a cork. |
| Shore | With `shore` the waves lose height where the water is shallow, run a little way up a beach and back, and leave foam where they do. | The plugin reads the ground under the sheet into a grid of heights (the `Bed`): the scene's meshes, looked at from straight above, on the CPU. A game that knows its ground puts its own `Bed` and `BedGiven` on the sheet, and nothing is read (the Forest's pond takes its bed from the terrain's heights). A wave eases from the depth of a quarter of its length to 35% of its height at the shore. The shader and the game read the same grid. |
| Horizon | With `endless` the sheet has no far edge. | A skirt of triangles from the sheet's edge to 40 km out. The swell moves the sheet within its `size`; the skirt is level. |
| Ripples and flow | Two layers of ripples, carried along by `flow`. Still water still drifts. | One tiling texture of slopes, made at start-up from a sum of waves, read twice at two scales and speeds, in world space. |
| Depth | The bed shows through at the edge and gives way to the water's own colour as more water is in the way. | The camera's depth prepass says how far behind the surface the bed is. That distance is the thickness Bevy's own transmission bends and absorbs through, and the water's `color`, lit like a matt surface, takes over with it. What is seen through the water is bent as by 60 cm of it at most, and less towards the edges of the picture: Bevy reads the bent place out of the frame's own picture, and past its edge there is nothing to read. |
| Edge | The water has no line where it meets a beach or a wall: its last few centimetres give way to the ground as it is without water. | Where the water in front of a pixel is under 3.5 cm deep (more far off, where that is less than a pixel) the pixel goes over to the picture Bevy keeps of the scene before anything see-through is drawn. Foam, glint and mirror go with it. |
| Foam | Where the water meets something; in streaks on a current; on a crest that is about to break and behind it for two seconds; where a wave is as high as the water is deep; along a shore, a line of new foam as a wave comes in and lace left behind as it goes out; where filling water runs fast or falls; and where something has churned it. | Each of those is an amount of new foam or of foam that is left. New foam is a closed white mass with a lumpy top; as it ages it is lace, the films between bubbles, and then clumps where films met. It is drawn from one tiling texture made at start-up (`foam.rs`): the lace of bubbles of three sizes, the lumps of closed foam, and slow patches that make it lie in rags. Each channel is spread evenly over its range, so the share of the surface whitened is the amount asked for. It is read twice, at two sizes, one turned against the other. A crest's edge is torn by the same texture, and whitecaps come in groups. Thick foam is matt white and a little brighter than a matt surface; lace has the water's colour in it. |
| Rings and wakes | Anything with `Stirs` leaves rings where it moves through the water or bobs in it; a `Splash` message leaves one. A boat under way leaves a wake and churned foam. | A sheet keeps its last 32 rings. Each is a few waves behind a front that widens at 1.1 m/s for 7 seconds. The wake's V is what the rings left along a course make together. |
| Rain | Rings that widen and die, as many as `rain` says. | Drawn in the shader, a drop to a cell of a grid at a time. |
| The mirror | The scene above the water, upside down in it. | A second camera under the water, where the viewer's reflection would stand, draws the scene into a picture half the view's size. Its near plane is the water's level, so nothing under the water is in it. It does not see the water itself: the water is drawn on its own render layer (`WaterLayer`, 9 unless the app says otherwise), which the `WaterViewer` is given and the mirror is not. Seen from below, the water's underside would cover all the mirror is there to show. Where the viewer has Bevy's atmosphere, so does the mirror, and the sky is in the picture; so are the clouds, where they are on a layer the viewer sees. `Water::reflect` is the switch. The swell tilts the picture as a ripple does. |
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
| It costs the CPU | A step is a pass over the grid. The basin in the Harbour is 184 by 144 cells and Sponza's court 320 by 175; at 60 frames a second a frame takes one or two steps, and never more than eight. Each sheet uploads its grid, four floats a cell, every frame. |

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

## What it costs

The mirror draws the scene again, with a second set of the sun's shadow
cascades, and the surface is lit twice (the water and its body). Sponza on an
RTX 4090 at 1600x900: 342 frames a second dry, 205 under level water.

The Harbour, with a swell on a 400 by 400 cell sheet, the shore's bed, the
mirror, 32 rings and the basin filling: 230 frames a second on the same GPU
at 1600x900 under Vulkan, in a development build. The bed of its 400 m sheet
is 1024 by 871 cells, read once when the scene has arrived.

## What it does not do yet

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

# A node of the scene file that rides it, by the start of its name.
[[float]]
node = "Launch"
size = [1.9, 5.6]
lag = 0.12
stirs = 1.0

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
`rise_seconds`): Sponza's **High water** layer is that.

In the demo the water takes the weather's rain, and the mirror is left out
on a GPU that runs the pack with reduced textures.
