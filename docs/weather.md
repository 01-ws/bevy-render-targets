# Weather

`bevy_render_weather` ([crate](../crates/bevy_render_weather)) is weather for
a Bevy game: one state that everything showing weather reads. It is library
code, and the demo uses nothing of it a game could not.

```rust
use bevy::prelude::*;
use bevy_render_weather::{Weather, WeatherCamera, WeatherKind, WeatherPlugin};

App::new()
    .add_plugins((DefaultPlugins, WeatherPlugin::default()))
    .add_systems(Startup, |mut commands: Commands, mut weather: ResMut<Weather>| {
        commands.spawn((Camera3d::default(), WeatherCamera));
        weather.set(WeatherKind::Rain, 30.0); // rain, arriving over half a minute
    })
    .run();
```

## The state

`Weather` holds the conditions as they are this frame and what they are
turning into. `set(kind, seconds)` names a kind; `set_conditions` takes
numbers of your own.

| Kind | Cloud | Rain | Visibility | Wind | Lightning |
| --- | --- | --- | --- | --- | --- |
| Clear | as the day has it | none | clear | 2 m/s | |
| Overcast | 0.92 | none | 6 km | 3 m/s | |
| Drizzle | 0.95 | 0.25 | 1.2 km | 3 m/s | |
| Rain | 1.0 | 0.6 | 400 m | 6 m/s | |
| Storm | 1.0 | 1.0 | 180 m | 14 m/s | 6 a minute |
| Fog | 0.85 | none | 45 m | 0.5 m/s | |

A change is eased over its seconds. Wetness follows the rain on its own
clock: a street is wet through twelve seconds into a downpour and takes three
minutes to dry. `Weather::frozen` holds everything still, for a capture that
has to come out the same twice.

## What shows it

| Part | What it does | How |
| --- | --- | --- |
| Rain | Streaks around every `WeatherCamera`, at five depths, leaning with the wind, hidden by whatever is in front of them. | Five spheres around the camera with the streaks drawn by a fragment shader, placed in the world and not on the screen. |
| No rain under a roof, less under a tree | A streak is not drawn where the sky is not open above it, and under a tree's crown as many streaks fall as the crown has gaps. | A directional light that points the way the rain falls and gives next to no light (`RainCover`). Bevy draws its shadow map like any other light's, and that map is where the sky is open. The rain shader reads it at eight places over a disc a metre and a half across and takes the share that is open (no wider: rain comes in under the edge of a roof by as much). Each column of drops has its own share at which it gets through, so rain thins under a crown and does not just grow faint. One look at one point (as it was until 12 December) says "leaf" or "gap", which chopped the streaks into dashes under a tree and left as much rain as in the open. |
| Lightning | A flash lights the street, the rain and the mist for a tenth of a second, with a second, fainter stroke after it. It does not reach under a roof. | The cover light, bright. |
| Wet surfaces | Rough surfaces darken and gloss over; smooth ones gloss a little more; metals keep their colour. They dry again. | The `StandardMaterial`s themselves are changed, in sixteen steps, so it works with ray-traced lighting too. |
| Fog | The scene fades into mist with distance, as bright as the daylight makes it. | Bevy's `DistanceFog` on the camera, and one far sphere (the veil) for the sky, which Bevy's fog does not cover. |
| Thin mist indoors | A camera under a roof sees little mist. | `Shelter`: the plugin looks straight up from the camera four times a second with a CPU ray. |
| Sun and sky | Cloud takes the sun first and the sky's light later. | `sun_through`, `sky_through`, `cloud_cover`, `cloud_tint`: numbers. A `WeatherSun` light is dimmed for you; an application with its own day cycle applies them itself, as the demo does. |
| Wind | `Weather::wind()`, for whatever sways, drifts or leans. | A number. Only the rain uses it so far. |

## What it does not do yet

- **Drops do not land.** No splashes, no ripples, no puddles, nothing runs
  down a wall or a window pane.
- **A surface is wet under a roof too**, unless it is said to be indoors
  (`WetSurfaces::keep_dry`; in a pack, `indoors = true` on a file).
  A colonnade's floor is as wet as the courtyard's.
- **Mist is one setting for a view.** Seen from indoors, the street through
  the window is in the room's thin mist.
- **The sky's light under cloud is a clear sky's, tinted.** Bevy's atmosphere
  knows no cloud. `cloud_tint` makes the sky's light white on average, but a
  glossy surface that mirrors the sky overhead still mirrors it blue (the
  Classroom's desks, Sponza's wet floor).
- **Nothing sways.** Foliage and cloth do not take the wind.
- **No snow, hail or sand.**
- **The look upwards for shelter needs the scene's meshes on the CPU.** A
  scene that keeps them on the GPU only is always "in the open"; set
  `Shelter::held` yourself.

## In the demo

The Scene menu has a **Weather** row; a change takes eight seconds. The dev
API takes `bistro.set weather=<clear|overcast|drizzle|rain|storm|fog>` and
makes it at once, the ground as wet as that weather leaves it; `state` reports
`settings.weather`. In rain the picture never holds still, so `bistro.settle`
runs to the end of its time: wait a few seconds instead.

The demo's sun is dimmed through the cloud shade it already had, so the
street probe and the dining room's light follow the weather without knowing
of it. Rain is drawn on its own render layer, which the street probe's
capture camera does not see.

A pack says what is indoors: `indoors = true` on a `[[file]]`
([`packs.md`](packs.md)). The Classroom's one file is, and the Bistro's dining
room.
