# Dev API: drive one running demo

The dev API is a live control surface for the Bistro demo: start it **once**,
then set settings, read what runs, wait for the picture to settle, take
screenshots and measure frames from outside, without relaunching it for each
test. It is for developers and automated agents; players never see it.

It is the [Bevy Remote Protocol](https://docs.rs/bevy_remote/0.20.1)
(`bevy_remote`: JSON-RPC 2.0 over HTTP) with a few methods of the demo's own,
`bistro.*`. It is off unless switched on, listens on 127.0.0.1 only, and is
only in a build with the `dev-api` feature.

```powershell
# Build once (add the vendor features you test, e.g. `full` for DLSS).
cargo build -p bistro_demo --release --features "full dev-api"

# Start once: 1 is BRP's default port, 15702; any other port from 1024 works.
$env:BISTRO_DEV_API = "1"
$env:BEVY_ASSET_ROOT = (Get-Location).Path
target\release\bistro_demo.exe

# Then, from another shell, as often as needed:
python scripts\dev-api.py settle                       # waits for the scene, then a still picture
python scripts\dev-api.py set upscaler=dlss quality=balanced
python scripts\dev-api.py state
python scripts\dev-api.py screenshot runs\a\dlss-balanced.png
python scripts\dev-api.py measure 300
python scripts\dev-api.py sweep --upscalers off,fsr31,dlss --ao cortao,hbao --cameras 0,2 --out runs\a
python scripts\dev-api.py quit
```

The code: `crates/bistro_demo/src/dev_api.rs`. The client:
`scripts/dev-api.py` (Python 3, standard library only).

## Switching it on

| | |
| --- | --- |
| `BISTRO_DEV_API=1` | Serve on 127.0.0.1:15702 (also `on`, `true`, `yes`) |
| `BISTRO_DEV_API=<port>` | Serve on 127.0.0.1:`<port>` (1024 to 65535) |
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

**What else changes while it is on.** Like a capture plan, a run with the
dev API neither reads nor writes the settings file and never starts in safe
mode (`persist.rs`): it starts from the defaults and the `BISTRO_*`
variables, and what you set is not saved for the player. Bevy's
`SystemInformationDiagnosticsPlugin` runs, for the process's memory in
`bistro.state`.

## How requests are carried out

Bevy's BRP methods answer within the frame they are asked. A settle, a
screenshot or a measurement takes many frames, so the demo takes the
`bistro.*` requests out of BRP's mailbox before Bevy's dispatcher reads it,
queues them, and answers each when it is done: **one at a time, in the order
they came**, in the main world between frames, while the demo renders as
usual. Send the next request after the answer to the last one (the script
does). Bevy's own methods (`world.query`, `world.get_resources`,
`rpc.discover`, ...) work as Bevy documents them; `rpc.discover` does not list
the `bistro.*` methods.

`bistro.set`, `bistro.screenshot` and `bistro.measure` need the scene ready to
render (loaded, shaders compiled, the loading screen gone); before that they
are refused with what is still loading. `bistro.settle` waits for it, so it is
the first call to make after starting the demo. `bistro.state` always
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
  -d '{"jsonrpc":"2.0","id":1,"method":"bistro.set","params":{"upscaler":"fsr31","quality":"performance"}}'
```

### `bistro.set`

Changes settings, **at once**: nothing is staged as in the menu, and a window
change needs no confirmation. Params: the settings to change, by key.

- **A capture plan's keys**, with the same values and checks
  ([`capture-plan.md`](capture-plan.md), "set"): `camera` (0 to 6), `ao`,
  `upscaler`, `quality`, `lighting`, `denoiser` (`solari_denoiser`), `restir`
  (`solari_restir`), `present`, `auto_exposure`, `time_hours`. As in a plan, a
  denoiser brings the ReSTIR setting it was measured best with, unless
  `restir` is set too.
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
  | `clouds`, `cloud_shade` | `on`, `off` | Clouds, Cloud shade |
  | `cloud_quality` | `high`, `low` | Cloud quality |
  | `translucency` | `on`, `off` | Translucency |
  | `street_reflections` | `on`, `off` | Street reflections |
  | `window` | `fullscreen`, `windowed` | Window |
  | `fps_limit` | `off`, `30`, `60`, `90`, `120`, `144`, `165`, `240` | FPS limit |
  | `performance_overlay` | `on`, `off` | Performance overlay (F1) |
  | `position_readout`, `bloom`, `transmission` | `on`, `off` | Debug menu |
  | `cortao_buffer` | `picture`, `occlusion`, `bent_normals` | CORTAO buffer |

  `on`/`off` rows also take `true`/`false`.
- `reflection_resolution`: the Reflection resolution slider, 25 to 100 (%).
- `menu_bar`: `on`/`off`, the menu bar (`H`). Off for screenshots without it.

The settings go through the paths the menus and plans use. The heavy ones
(upscaler, quality, frame generation, AO and its resolution, lighting,
denoiser, ReSTIR, reflection resolution, window) are priced **as one set** by
the GPU memory gate, as the menu's Apply prices them
([`gpu-memory.md`](gpu-memory.md)): a set that does not fit is not made at all,
and the answer says why (`applied: false`, `refused`). A set that fits is
written in Apply's order (what switches off first). Then the light ones, at
once. A setting this machine cannot run (an upscaler not built in, Solari on a
GPU without ray tracing) is set all the same, as a plan sets it, and listed in
`unavailable`; `state` says what runs instead.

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

### `bistro.state`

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
`p99_ms`, `fps_1pct_low`, `max_ms`). Besides:

| Field | |
| --- | --- |
| `settings` | Every `bistro.set` key and what it is set to |
| `camera`, `camera_name` | The static camera last gone to |
| `quality_held` | The quality the gate holds the camera at, when the one asked for does not fit |
| `window` | `fullscreen` or `windowed` |
| `exposure_ev100` | The camera's exposure |
| `process_memory_mib` | The process's memory (after the first second) |
| `pipelines` | Bevy's pipeline cache: `total`, `compiling`, `failed` |
| `ready`, `not_ready` | The scene is ready to render; else what it waits for |
| `frame` | Bevy's frame count |

### `bistro.settle`

Waits until the picture is settled, with a capture plan's settle
([`capture-plan.md`](capture-plan.md), "settle"): at least `frames` frames
(default 60) and `seconds` seconds (1), the street's reflection cubemap
current, and with `until_stable` (**on by default here**, unlike a plan) the
picture no longer changing (`stable_threshold`, 0.05 luma levels); none of it
for longer than `max_seconds` (30). It first waits for the scene to be ready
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

### `bistro.screenshot`

Params: `path`, the PNG to write (folders are made; a relative path is relative
to the demo's working directory; the script makes it absolute). The frame is
read back from the GPU, as F12 and plans save it.

```json
{ "path": "C:\\runs\\a\\dlss.png", "width": 3840, "height": 2160, "bytes": 14123456,
  "luma_mean": 87.214, "blank_frame": false }
```

`blank_frame`: the picture is black or one flat colour (see
[`capture-plan.md`](capture-plan.md)).

### `bistro.measure`

Params: `frames` (default 240, at most 100000). Measures that many frames
from the next one and answers with `bistro.state`'s fields over them, and
`cpu_phases` (where the main and render threads spent the frames).

### `bistro.quit`

Answers `{ "quitting": true }`, then the demo quits cleanly.

## The script

`scripts/dev-api.py` mirrors the methods; it prints each answer as JSON, and
exits 0, 1 when the demo refuses (the error on stderr), 2 when nothing
answers. It finds the port in `BISTRO_DEV_API` (else 15702; `--port` to
choose) and waits up to a minute for the demo to start listening.

```sh
python3 scripts/dev-api.py set upscaler=dlss quality=balanced frame_generation=on
python3 scripts/dev-api.py state --frames 300
python3 scripts/dev-api.py settle until_stable=false frames=30
python3 scripts/dev-api.py screenshot out.png
python3 scripts/dev-api.py measure 300
python3 scripts/dev-api.py quit
```

Values are sent as JSON: `true`/`false` as booleans, numbers as numbers, the
rest as text.

**Sweeps.** `sweep` sets every combination of its lists in turn (the first
list changes slowest: `--cameras`, `--lighting`, `--ao`, `--upscalers`,
`--qualities`), and for each settles, saves a screenshot and measures
(`--frames`, default 240). It writes one JSON line per combination to
`<out>/sweep.jsonl`, with the screenshot beside it as `<name>.png`; names are
made as a plan's matrix makes them (`cam0-ao-hbao-fsr31`). A line has
`bistro.measure`'s fields and a capture line's `step`, `capture_index`,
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

A sweep is a capture plan run from outside: use a plan
([`capture-plan.md`](capture-plan.md)) for a run that must start from a known
state, with determinism mode, a fixed output size and metered exposure, and
the dev API to explore, iterate on a fix, or drive the demo from an agent.
