# Dev API: drive one running demo

The dev API is a live control surface for the demo. Start the demo **once**,
then set settings, read what runs, wait for the picture to settle, take
screenshots and measure frames from outside, without relaunching it for each
test. It is for developers and scripts; players never see it.

It is the [Bevy Remote Protocol](https://docs.rs/bevy_remote/0.20.1)
(`bevy_remote`: JSON-RPC 2.0 over HTTP) with a few methods of the demo's own,
`demo.*`. It is off unless switched on, listens on 127.0.0.1 only, and is
only in a build with the `dev-api` feature.

```powershell
# Build once (add the vendor features you test, e.g. `full` for DLSS).
cargo build -p demo --release --features "full dev-api"

# Start once: 1 is BRP's default port, 15702; any other port from 1024 works.
$env:BRT_DEV_API = "1"
$env:BEVY_ASSET_ROOT = (Get-Location).Path
target\release\demo.exe

# Then, from another shell, as often as needed:
python scripts\dev-api.py settle                       # waits for the scene, then a still picture
python scripts\dev-api.py set upscaler=dlss quality=balanced
python scripts\dev-api.py state
python scripts\dev-api.py screenshot runs\a\dlss-balanced.png
python scripts\dev-api.py measure 300
python scripts\dev-api.py sweep --upscalers off,fsr31,dlss --ao cortao,hbao --cameras 0,2 --out runs\a
python scripts\dev-api.py quit
```

The code: `crates/demo/src/dev_api.rs`. The client:
`scripts/dev-api.py` (Python 3, standard library only).

## Switching it on

| | |
| --- | --- |
| `BRT_DEV_API=1` | Serve on 127.0.0.1:15702 (also `on`, `true`, `yes`) |
| `BRT_DEV_API=<port>` | Serve on 127.0.0.1:`<port>` (1024 to 65535) |
| unset, `0`, `off` | Off (the default) |

Another value stops the demo with exit code 2, as does setting it in a build
without the `dev-api` feature. The log says where it listens:
`dev API: Bevy Remote Protocol on http://127.0.0.1:15702 (...)`. Bevy's render
world also serves its own BRP methods on 127.0.0.1:15703 (`bevy_remote`
picks that port; it cannot be moved).

**Why a feature.** `bevy_remote` brings an HTTP server (hyper, async-io) and
turns on Bevy's `serialize` feature in every Bevy crate, which rebuilds most
of Bevy. The shipping build has neither. Build the dev API into its own
target folder if you switch between the two often.

**What else changes while it is on.** Like every run, one with the dev API
starts from the defaults and the `BRT_*` variables, and nothing you set
is kept. Bevy's
`SystemInformationDiagnosticsPlugin` runs, for the process's memory in
`demo.state`.

## Without a window

`BRT_HEADLESS=1` runs the demo offscreen: no operating-system window and
no swap chain. The view is drawn into an image of the size the window would
have had (`--width`, `--height`), the menus and the main menu are drawn
over it as ever, and `demo.screenshot` reads that image. Nothing else
differs, and the dev API is the way to drive it:

```sh
BRT_HEADLESS=1 BRT_DEV_API=1 cargo run -p demo --features dev-api
```

Use it wherever the display cannot be counted on: a build server, a test
machine, a desktop reached over a remote session. A window's frames go
through the display's compositor. With the session disconnected or the
screen asleep the demo runs at one frame a second, vsync or not, and every
measurement taken that way is of the wait.

Frames are not paced by a display offscreen, so `demo.measure` gives the
renderer's own frame rate, as with vsync off. `BRT_HEADLESS=<fps>` (2 or
more) holds the demo to that rate instead.

The CPU is kept at most four frames ahead of the GPU, much as a swap chain
keeps a window: each frame ends by waiting for the one four before it to be
drawn.
Without that wait, wherever the GPU is the slower side, frames pile up behind
it. The frame rate measured is then that of the pile, during the heavy stretch
and for the rest of the run (CHALLENGES.md, W25). Measurements taken offscreen
before that wait existed (commit `572be80` and earlier) are wrong wherever the
GPU was the limit. `BRT_FRAMES_IN_FLIGHT=n` sets another depth than four,
and `0` takes the wait away: for finding what the wait costs on a GPU, not
for measuring with.

## How requests are carried out

Bevy's BRP methods answer within the frame they are asked. A settle, a
screenshot or a measurement takes many frames. So the demo takes the
`demo.*` requests out of BRP's mailbox before Bevy's dispatcher reads it,
queues them, and answers each when it is done. It answers **one at a time, in
the order they came**, in the main world between frames, while the demo
renders as usual. Send the next request after the answer to the last one (the script
does). Bevy's own methods (`world.query`, `world.get_resources`,
`rpc.discover`, ...) work as Bevy documents them; `rpc.discover` does not list
the `demo.*` methods.

`demo.set`, `demo.screenshot` and `demo.measure` need the scene ready to
render (loaded, shaders compiled, the loading screen gone); before that they
are refused with what is still loading. `demo.settle` waits for it, so it is
the first call to make after starting the demo. `demo.state` always
answers.

Errors are JSON-RPC errors: `-32601` an unknown method, `-32602` params that do
not read (an unknown key or value, with what is known), `-32000` a request
that cannot be carried out now (the scene not ready, a screenshot not
written).

## Methods

Every request is `POST http://127.0.0.1:<port>/` with a JSON-RPC body; the
answer's `result` is shown below. With curl:

```sh
curl -s -X POST http://127.0.0.1:15702/ -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"demo.set","params":{"upscaler":"fsr31","quality":"performance"}}'
```

### `demo.set`

Changes settings, **at once**: nothing is gathered as in the menu, and a window
change needs no confirmation. Params: the settings to change, by key.

- **A capture plan's keys**, with the same values and checks
  ([`capture-plan.md`](capture-plan.md), "set"): `camera` (0 to 6), `ao`,
  `upscaler`, `quality`, `lighting`, `denoiser` (`solari_denoiser`), `restir`
  (`solari_restir`), `present`, `auto_exposure`, `time_hours`. As in a plan, a
  denoiser brings the ReSTIR setting it was measured best with, unless
  `restir` is set too. `time_hours` holds the clock at that hour on the
  default arc (heading 0, noon at 75 degrees), whatever the scene's sun, so
  that a time is the same sky in every run; `demo.sun` with `time_hours`
  is the hour on the scene's own arc.
- **The menu's rows that plans do not set**, with the values the row shows,
  in lower case with `_` for spaces:

  | Key | Values | Menu row |
  | --- | --- | --- |
  | `frame_generation` | `on`, `off` | Frame generation |
  | `vbao_quality`, `cacao_quality`, `hbao_quality` | `low`, `medium`, `high`, `ultra` | AO quality |
  | `cacao_resolution`, `hbao_resolution`, `cortao_resolution` | `half`, `full` | AO resolution |
  | `sun_shadows` | `on`, `off` | Sun shadows |
  | `shadow_quality` | `high`, `low` | Shadow quality |
  | `contact_shadows` | `off`, `sun`, `sun_and_lamps` | Contact shadows |
  | `lamps` | `on`, `off` | Lamps |
  | `lamp_range` | `full`, `half` | Lamp light range |
  | `lamp_shadows` | `on`, `off` | Lamp shadows |
  | `depth_of_field`, `motion_blur`, `haze`, `vignette`, `warm_grade` | `on`, `off` | Depth of field, Motion blur, Haze, Vignette, Warm grade |
  | `clouds`, `cloud_shade` | `on`, `off` | Clouds, Cloud shade |
  | `weather` | `clear`, `overcast`, `drizzle`, `rain`, `storm`, `fog` | Weather ([`weather.md`](weather.md)). Made at once, the ground as wet as that weather leaves it. In rain the picture never holds still: `demo.settle` runs out its time, and so does anything that settles first (`shot --clean`); with rain, water or a geometry cache playing, take `screenshot`s. `state`'s `lighting.weather` has the weather in numbers (rain, wetness, the flash of lightning this frame, the cover light's strength, how sheltered the camera is). |
  | `scatter` | `low`, `medium`, `high`, `ultra` | Scatter detail ([`scatter.md`](scatter.md)): how much of a scene's scatter is drawn. It starts at `medium`, `low` on a GPU that shares its memory with the system (`BRT_SCATTER` overrides). `state` and `measure` carry `scatter`: `detail`, `scale` (under 1 where the rule was scaled down to fit the detail's most triangles or entities), `copies` in the tables, `drawn`, `entities`, `triangles`, `left_out`, `waiting`. Compare two measurements of a scene with scatter only at the same `detail`. |
  | `cloud_quality` | `high`, `low` | Cloud quality |
  | `translucency` | `on`, `off` | Translucency |
  | `street_reflections` | `on`, `off` | Street reflections |
  | `window` | `fullscreen`, `windowed` | Window |
  | `fps_limit` | `off`, `30`, `60`, `90`, `120`, `144`, `165`, `240` | FPS limit |
  | `performance_overlay` | `on`, `off` | Performance overlay (F1) |
  | `position_readout`, `bloom`, `transmission` | `on`, `off` | Debug menu |
  | `cortao_buffer` | `picture`, `occlusion`, `bent_normals` | CORTAO buffer |
  | `water_reflections`, `water_shore` | `on`, `off` | The Scene menu's Water rows, Reflections and Shore: every sheet of the shown scene that does not fill. Without water the menu does not offer them, and `unavailable` says so. |

  `on`/`off` rows also take `true`/`false`.
- `reflection_resolution`: the Reflection resolution slider, 25 to 100 (%).
- `main_menu`: the main menu, `on` or `off`; `main_menu_demo`, a pack's
  id: the demo it has chosen; `main_menu_view`, its screen (`demos`, `all`,
  `system`); and `main_menu_details`, `on` or `off`: the panel of what the
  chosen demo shows ([`packs.md`](packs.md)).
- `menu_bar`: `on`/`off`, the menu bar (`H`). Off for screenshots without it.

The settings go through the paths the menus and plans use. The heavy ones
(upscaler, quality, frame generation, AO and its resolution, lighting,
denoiser, ReSTIR, reflection resolution, window) are priced **as one set** by
the GPU memory gate, as the menu prices what it gathers
([`gpu-memory.md`](gpu-memory.md)). A set that does not fit is not made at all,
and the answer says why (`applied: false`, `refused`). A set that fits is
written in the menu's order (what switches off first). Then the light ones, at
once. A setting this machine cannot run (an upscaler not built in, Solari on a
GPU without ray tracing) is set all the same, as a plan sets it, and listed in
`unavailable`. `state` says what runs instead.

The answer comes three frames later, with the state then:

```json
{
  "applied": true,
  "set": { "upscaler": "dlss", "quality": "balanced" },
  "unavailable": [],
  "state": { "upscaler_running": "Dlss", "quality": "Balanced", "...": "..." }
}
```

```json
{
  "applied": false,
  "set": { "lighting": "solari" },
  "refused": "Solari: needs about 1.6 GB of GPU memory; 0.4 GB free",
  "state": { "...": "..." }
}
```

### `demo.state`

What runs. Params (optional): `frames`, the newest frames the statistics are
over (default 120, at most 1000).

The fields of a capture plan's line (`bench.rs` and `capture.rs`): `adapter`,
`backend`, `driver`, `output`, `present`, `viewport`, what is asked
(`upscaler_requested`, `quality`, `ao`, `lighting`, `solari_denoiser`,
`solari_restir`) and what runs (`upscaler_running`, `lighting_running`,
`solari_denoiser_running`, `ao_running`) with the reasons where something does
not (`upscaler_unavailable`, `upscaler_failed`, `lighting_unavailable`,
`solari_denoiser_unavailable`, `ao_unavailable`), `gpu_memory_mib` (the gate's
budget: `used`, `budget`, `available`, `source`) and `gpu_memory_refused`,
and the frame-time statistics (`frames`, `mean_ms`, `fps`, `p50_ms`, `p95_ms`,
`p99_ms`, `fps_1pct_low`, `max_ms`, and the stalls: `stall_frames`, how many
frames took more than three times the median, and `stall_ms`, the time they
took beyond it). Besides:

| Field | |
| --- | --- |
| `settings` | Every `demo.set` key and what it is set to |
| `camera`, `camera_name` | The static camera last gone to. The view may have left it since: see `view` |
| `view` | Where the view is and through what lens: `position`, `yaw_deg`, `pitch_deg`, `fov_degrees`, `mode` (`static`, `walk`, `fly`). Every scene starts in `fly`, at its first camera's place but with the scene's field of view and not that camera's own. What a scene draws follows the lens, so go to a camera by name before a measurement that is to be compared with another |
| `quality_held` | The quality the gate holds the camera at, when the one asked for does not fit |
| `window` | `fullscreen` or `windowed` |
| `exposure_ev100` | The camera's exposure |
| `upscaler_exposure` | With an upscaler on: what it is told the picture's colour is multiplied by before it is shown, which is what auto exposure adds (2 to the power of its stops; 1 with auto exposure off). XeSS takes it ([`xess.md`](xess.md), "Exposure") |
| `lighting` | What lights the picture: `sun` (`illuminance_lux`, `color`, `shadows`), `atmospheres` (how many there are: one), `sky_light_intensity` (what the scene asks of the sky) and `environment_map_intensity` (what the camera has), and `auto_exposure`: `on`, and when it has measured, `measured_log2` (the picture's brightness), `stops` (what it adds to the exposure now) and `target_stops` (where it is heading) |
| `process_memory_mib` | The process's memory (after the first second) |
| `pipelines` | Bevy's pipeline cache: `total`, `compiling`, `failed` |
| `ready`, `not_ready` | The scene is ready to render; else what it waits for |
| `frame` | Bevy's frame count |

### `demo.settle`

Waits until the picture is settled, with a capture plan's settle
([`capture-plan.md`](capture-plan.md), "settle"): at least `frames` frames
(default 60) and `seconds` seconds (1), a pack probe's reflection cubemap
current, and with `until_stable` (**on by default here**, unlike a plan) the
picture no longer changing (`stable_threshold`, 0.05 luma levels). None of it
is waited for longer than `max_seconds` (30). It first waits for the scene to be ready
to render.

```json
{
  "settled": { "frames": 118, "seconds": 2.04, "reflections": true, "converged": true,
               "until_stable": { "still": true, "samples": 9, "changes": [0.31, 0.04, 0.02, 0.01, 0.01] } },
  "converged": true,
  "seconds": 2.04,
  "waited_for_ready_seconds": 0.0
}
```

`converged: false`: `max_seconds` cut it short.

### `demo.screenshot`

Params: `path`, the PNG to write (folders are made; a relative path is relative
to the demo's working directory; the script makes it absolute). The frame is
read back from the GPU, as F12 and plans save it.

Of a scene that moves, two pictures are two moments. `clip_seconds` makes
them one. The scene's animation is put there, then `frames` frames go by
(default 60), each `step_ms` long (default 16.667) whatever the machine took
over it. The picture is of the last. Everything that moved in those
frames moved the same way in every run ([`range.md`](range.md)). For those
frames the exposure is held at what auto exposure was heading for, so two
pictures are as bright as each other and as the picture a player has. The
clock and the exposure go as they did afterwards. The script: `screenshot out.png --clip 3.8`, with
`--frames` and `--step-ms`. A scene with no animation playing refuses it.
A geometry cache is put at `clip_seconds` of its own time
too; its frames are decoded on another thread, so which of them shows at the
picture is close and not exact. `--frames 300 --step-ms 1` lets it catch up.

```json
{ "path": "C:\\runs\\a\\dlss.png", "width": 3840, "height": 2160, "bytes": 14123456,
  "luma_mean": 87.214, "blank_frame": false }
```

`blank_frame`: the picture is black or one flat colour (see
[`capture-plan.md`](capture-plan.md)).

### `demo.measure`

Params: `frames` (default 240, at most 100000). Measures that many frames
from the next one and answers with `demo.state`'s fields over them, and
`cpu_phases` (where the main and render threads spent the frames). That is
the mean of each phase, and the longest single frame of `main`, `acquire`, `record`,
`queue_submit` and `present` (`queue_submit_max_ms` and so on), which says
which phase a stall was in.

### `demo.scenes`

No params. The packs ([`packs.md`](packs.md)), each with its `origin`
(`bundled` or `installed`), its `state` (`ready`; `available` with
`download_bytes`; `installing` with `stage` and `progress` from 0 to 1;
`failed` with the `error`), its `fit` on this machine's GPU (`full`,
`low_end`, `too_small`, `unknown`), whether its `textures` are as published or
reduced, its static cameras (`index`, `name`, `position`,
`forward`), and which one is shown.

### `demo.scene`

Params: `scene` (a pack's id), and `wait` (default true). Changes the scene
through the path the main menu takes: the old scene is cleared, the new one
spawned into the shared pipeline, and the loading screen shown until it is
ready. A pack that is `available` is installed first, in the background, and
shown when it is in. With `wait` the answer comes then (a download can take
minutes: give the client a timeout to match), and an install that fails is
the error. With `wait` the answer has
`ready`, the `seconds` it took and the new scene's `cameras`; with
`wait: false` it comes once the change is made. A scene that does not become ready
is an error with what was still pending.

### `demo.layer`

Without params, the shown scene's layers ([`packs.md`](packs.md), "Layers"):
each one's `id`, `name`, whether it is `on`, and whether the menus offer it
on this GPU (`offered`; where they do not, `not_offered` says why). With
`layer` (an id) and `on` (true or false) it switches that layer and answers
the list. Unlike the Scene menu's button it switches on a layer that is not
offered: that is how such a layer is tested where it is not offered.

A layer is loaded with its scene, and switching it loads nothing, unless its
manifest says `preload = false`: that one is loaded when it is first
switched on, the answer comes back before it is in, and `demo.settle`
waits for it.

### `demo.camera`

Without params, the view's pose: `position`, `forward`, `yaw_deg` (0 looks
along -Z, 90 along +X, as the overlay's YAW), `pitch_deg`, `fov_degrees`,
`near`, `far`, the camera `mode`, and `camera`/`camera_name` when it stands
on a static camera.

With params it puts the view somewhere, as a static camera does (the view
jumps, temporal history is cut, free movement stops), and answers the new
pose:

| Params | The view |
| --- | --- |
| `camera`: an index or a name | On that static camera of the shown scene |
| `position`: `[x, y, z]`, `look_at`: `[x, y, z]` | There, looking at the point |
| `position`, `yaw_deg`, `pitch_deg` | There, with that heading |
| `fov_degrees` (alone or with any of the above) | The vertical field of view, 5 to 150 |

This is how a view is authored and checked without touching the window:
place it, `demo.settle`, `demo.screenshot`, read the picture, adjust.

### `demo.sun`

Without params, where the sun is: `azimuth_deg` (0 has it over +Z),
`elevation_deg` (positive above the horizon), `illuminance_lux`, whether the
`clock` moves it, whether it is `held` at an hour, `time_hours`, and the
sun's `orbit_deg` round the scene (0 is the scene's own sun) and the
arc's `noon_elevation_deg`.

Every scene has an arc of its own: the default arc turned and raised to pass
through the sun the scene's manifest gives ([`demo.md`](demo.md), "Sky,
day/night, and moon"). The params move the sun one of two ways:

| Params | The sun |
| --- | --- |
| `azimuth_deg` and `elevation_deg` (-90 to 90) | Placed there, as the Sun azimuth and Sun elevation sliders place it. The clock stops, and the arc is put through the sun. |
| `time_hours` (0 to 24), `orbit_deg`, `noon_elevation_deg` (1 to 90), any of them | Along the arc, as the Time of day, Sun orbit and Noon elevation sliders move it. `time_hours` holds the clock at that hour: the sun's strength, the exposure and the lamps follow, as at that hour of the day cycle. `orbit_deg` swings the sun round the scene, about the vertical through its origin, at the height its hour gives, and `noon_elevation_deg` raises or lowers the arc; without `time_hours` the clock stays as it was, and a sun placed by hand moves with them. |
| `swap: true`, alone | Day to night or back, as N does: the sun goes to the scene's `[sun.night]` (or back to its day) over the night's `seconds`. The answer's `swap_progress` (0 to 1, null when none is under way) follows it, and `night` says where it goes (`azimuth_deg`, `elevation_deg`, `seconds`, `clouds_faster`). `dev-api.py sun --swap`. |

The ways do not mix in one request. The answer is the sun as it is
after the request. `demo.set`'s `time_hours` is the default arc's hour,
for runs that must match; this one is the scene's.

### `demo.fire`

Without params, the shown scene's fires (bevy_render_fire, [`fire.md`](fire.md)) in
the words of a manifest's `[[fire]]`: `count`, and each one's `name`, `kind`,
`position`, `scale`, `brightness`, `light`, `smoke`, `fuel` and `wind`.

| Params | What |
| --- | --- |
| `kind` and `position`, and any of `name`, `scale`, `brightness`, `light`, `smoke`, `fuel`, `wind` | Lights a fire there, checked as a manifest's is. It goes with the scene. |
| `clear: true` | Puts out every fire of the shown scene (its pack's too); with a `kind` and a `position` as well, the new one is the only one. |

Authored effects (`[[effect]]`, [`vfx.md`](vfx.md)) are not listed here.

### `demo.water`

Without params, the shown scene's water in the words of a manifest's
`[[water]]` ([`packs.md`](packs.md)): `sheets` (how many sheets there are
that do not fill; water that fills is left out), and the first one's `size`,
`foam`, `reflect`, `reflection`, `edge_foam`, `edge_foam_depth`,
`shore_foam`, `waves`, `wave_length`, `swell`, `swell_length`,
`swell_towards`, `chop`, `clarity`, `pace`, `color` (sRGB), `flow`, `shore`,
`endless` and `rain` (the weather's). With params it changes every such sheet
and answers the same: any of those keys but `size` and `rain`, with the
manifest's checks (`foam` 0 to 1, `reflection` 0 to 1, `edge_foam` and
`shore_foam` 0 to 2, `edge_foam_depth` 0 to 2 metres, `wave_length` over 0).
What is not given stays. The Scene menu's Water sliders follow.

```sh
python3 scripts/dev-api.py water '{"foam": 0.25, "reflection": 0.6, "edge_foam": 0.3}'
```

`swell`, `swell_length` and `endless` make the sheet's mesh again, and with
`shore` on a change of `swell` reads the ground under it again: the frame it
is made in is a long one.

### `demo.quit`

Answers `{ "quitting": true }`, then the demo quits cleanly.

## The script

`scripts/dev-api.py` mirrors the methods; it prints each answer as JSON, and
exits 0, 1 when the demo refuses (the error on stderr), 2 when nothing
answers. It finds the port in `BRT_DEV_API` (else 15702; `--port` to
choose) and waits up to a minute for the demo to start listening.

```sh
python3 scripts/dev-api.py set upscaler=dlss quality=balanced frame_generation=on
python3 scripts/dev-api.py state --frames 300
python3 scripts/dev-api.py settle until_stable=false frames=30
python3 scripts/dev-api.py screenshot out.png
python3 scripts/dev-api.py measure 300
python3 scripts/dev-api.py scenes
python3 scripts/dev-api.py scene proving-ground
python3 scripts/dev-api.py camera Glass
python3 scripts/dev-api.py camera --position 10,2,5 --look-at 0,1,0 --fov 50
python3 scripts/dev-api.py sun 30 45
python3 scripts/dev-api.py sun --time 17.8 --orbit 90
python3 scripts/dev-api.py water '{"foam": 0.25}'
python3 scripts/dev-api.py shot out/glass.png --scene proving-ground --camera Glass --clean
python3 scripts/dev-api.py quit
```

`shot` is the whole loop in one command: it changes the scene if asked,
places the view (`--camera`, or `--position` with `--look-at` or
`--yaw`/`--pitch`), settles, and saves the PNG. `--clean` leaves the menu
bar and the performance overlay out of the picture and puts them back.

A coordinate may begin with a minus: `--position -2,2,14` and
`--position=-2,2,14` are the same.

In a scene that moves (the Proving Ground's Range) `settle` never
finds the picture stable: use `settle until_stable=false frames=30`.

Values are sent as JSON: `true`/`false` as booleans, numbers as numbers, the
rest as text.

**Sweeps.** `sweep` sets every combination of its lists in turn (the first
list changes slowest: `--cameras`, `--ao`, `--upscalers`, `--qualities`),
and for each settles, saves a screenshot and measures
(`--frames`, default 240). It writes one JSON line per combination to
`<out>/sweep.jsonl`, with the screenshot beside it as `<name>.png`; names are
made as a plan's matrix makes them (`cam0-ao-hbao-fsr31`). A line has
`demo.measure`'s fields and a capture line's `step`, `capture_index`,
`requested`, `settled`, `converged`, `screenshot`, `luma_mean` and
`blank_frame`; a combination the gate refuses gets a line with `refused`.
Before the first, it switches the menu bar and the performance overlay off,
and sets what `--set key=value ...` gives; `--settle key=value ...` sets each
settle's params.

```sh
python3 scripts/dev-api.py sweep --cameras 0,2 --ao cortao,hbao,off \
  --upscalers off,fsr31,dlss --qualities quality,performance \
  --set lighting=raster time_hours=13 --frames 300 --out runs/rtx4090-vulkan
```

A sweep is a capture plan run from outside. Use a plan
([`capture-plan.md`](capture-plan.md)) for a run that must start from a known
state, with determinism mode, a fixed output size and metered exposure. Use
the dev API to explore, iterate on a fix, or drive the demo from a script.
