# Water

`bevy_render_water` ([crate](../crates/bevy_render_water)) is a level sheet
of water for a Bevy game. It is library code, and the demo uses nothing of it
a game could not.

```rust
use bevy::{core_pipeline::prepass::DepthPrepass, prelude::*};
use bevy_render_water::{Water, WaterPlugin, WaterViewer};

App::new()
    .add_plugins((DefaultPlugins, WaterPlugin))
    .add_systems(Startup, |mut commands: Commands| {
        commands.spawn((Camera3d::default(), DepthPrepass, WaterViewer));
        commands.spawn((
            Water {
                size: Vec2::new(40.0, 25.0),
                flow: Vec2::new(0.6, 0.0), // metres a second over the ground
                ..default()
            },
            Transform::from_xyz(0.0, 0.4, 0.0), // its surface is where it is
        ));
    })
    .run();
```

Change a field of `Water` and the water follows; move its entity and it
rises or falls.

## What the surface does

| Part | What it does | How |
| --- | --- | --- |
| Ripples and flow | Two layers of ripples, carried along by `flow`. Still water still drifts. | One tiling texture of slopes, made at start-up from a sum of waves, read twice at two scales and speeds, in world space: the mesh has no say. |
| Depth | The bed shows through at the edge and gives way to the water's own colour as more water is in the way. | The camera's depth prepass says how far behind the surface the bed is. That distance is the thickness Bevy's own transmission bends and absorbs through, and the water's `color`, lit like a matt surface, takes over with it. |
| Foam | A line where the water meets a wall or a column, and streaks drawn out along a current. | The same depth, near zero; and the texture's height channel, stretched along the flow and carried by it. |
| Rain | Rings that widen and die, as many as `rain` says. | Drawn in the shader, a drop to a cell of a grid at a time. |
| The mirror | The scene above the water, upside down in it. | A second camera under the water, where the viewer's reflection would stand, draws the scene into a picture half the view's size. Its near plane is the water's surface, so nothing under the water is in it. `Water::reflect` is the switch. |
| Light | The sun's glint, shadows on the water, fog, the sky's light. | It is `StandardMaterial` with an extension: the renderer's own. |

## White water

Water that is not a level sheet (a simulated flood played from a
[geometry cache](geometry-cache.md), a fall) has a material of its own,
`white_water(tint, foam_from, foam_to)`: Bevy's `StandardMaterial` again,
clear and glossy with `tint` in it, and white foam where the water is full
of air. Sponza's Flood layer is drawn with it.

Where that is, is the whole of it. Until 12 December foam was where the
water was fast (the speed is in the alpha of the mesh's vertex colour,
where the geometry cache puts it). In a burst nearly all of the water is
fast: 70 to 96% of the flood's vertices, in every frame, were over the
speed at which it turned white, and all of it white and matt is milk. Now:

| What | How |
| --- | --- |
| Foam where the surface is broken | Spray, crests and the edges of sheets bend tightly, and that is where air gets in. How tightly the surface bends is taken in the shader, from how far the normal turns across a pixel over how far the surface goes across it. Foam begins at a bend of 12 cm radius and is full at 3 cm. Broken water that is slow (under `foam_from`) stays clear. |
| White water, not a white surface | Fast water is churned through with air even where it is smooth. About four parts in ten of it are foam, in patches the size of a hand with clear water between them (three sizes of noise, falling slowly). |
| Foam that is bubbles | Its normal is tilted by a two-centimetre grain and its white varies with it, where a pixel is smaller than the grain; it lets a little light through. |
| Clear water that glitters | Small ripples tilt the clear surface, more the faster it goes, so the sun's highlights break up. |

It costs nothing that shows: Sponza with the flood playing runs at 300
frames a second on an RTX 4090 at 1600x900, as before.

What it is not: there is no spray in the air, only a surface. Clear water
in the sun shows the floor behind it and not the water behind it (Bevy's
transmission does not see other transmissive surfaces), so a deep mound of
it reads grey-green where it should be dark. And the noise stays where it
is in the world while the water goes through it.

## What it costs

The mirror draws the scene again, with a second set of the sun's shadow
cascades, and the surface is lit twice (the water and its body). Sponza on an
RTX 4090 at 1600x900: 342 frames a second dry, 205 under water.

## What it does not do yet

- **It is level and it is one flow.** No waves that move the surface, no
  water that runs downhill or round a column: the current is one direction
  for the whole sheet.
- **Nothing floats and nothing gets wet.** A column standing in it is dry
  above the line; nothing is pushed by the current.
- **One viewer.** The mirror is drawn for one `WaterViewer`.
- **The mirror shows no sky.** Where the reflection is of the sky the
  surface shows the sky's light as any glossy surface does, without the
  clouds.
- **Under the water there is nothing to see.** A camera below the surface
  gets no mirror and no underwater look.
- **Without a depth prepass** the water is everywhere as deep as its
  `clarity`.
- **It leaves no sampler to spare.** The surface uses the sixteenth and
  last sampler a fragment shader has on Metal. A camera or a material
  setting that adds one more to `StandardMaterial` will not draw it there.

## In a pack

A pack's manifest can say where there is water ([`packs.md`](packs.md)):

```toml
[[layer]]
id = "high-water"
name = "High water"

[[water]]
layer = "high-water"       # without one it is part of the scene
centre = [0.0, 0.3, 0.0]   # x, the height of its surface, z
size = [70.0, 45.0]
flow = [0.45, 0.12]
color = [0.36, 0.33, 0.24]
clarity = 0.7
rise_from = 0.35           # it comes up from this far under its height
rise_seconds = 14.0
```

Sponza's **High water** layer is this. It is not Intel's flood add-on,
which is a simulation of water bursting into the court: a 5.5 GB Alembic
cache of a mesh that changes every frame. That is Sponza's Flood layer,
played from a geometry cache ([geometry-cache.md](geometry-cache.md)).

In the demo the water takes the weather's rain, and the mirror is left out
on a GPU that runs the pack with reduced textures.
