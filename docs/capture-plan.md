# Capture plans

A capture plan runs many states of the Bistro demo in **one launch**:
camera x upscaler x quality x AO technique x lighting x denoiser. The demo
changes each setting live, the way the keyboard and the menus do, lets
temporal history settle, measures frame times, saves a screenshot and writes
one JSON line per capture, then exits. Relaunch only to change the GPU or the
graphics API.

`cargo xtask fidelity` then compares two runs (two GPUs, two APIs, two
builds) screenshot by screenshot.

```powershell
$env:BISTRO_PLAN = "scripts/plans/smoke.toml"
$env:BISTRO_PLAN_OUT = "captures/rtx4090-vulkan/smoke.jsonl"   # optional
$env:WGPU_BACKEND = "vulkan"                                      # optional
cargo run -p bistro_demo --release
cargo xtask fidelity captures/rtx4090-vulkan/smoke.jsonl captures/rx6850m-dx12/smoke.jsonl --out smoke-report.md
```

The code: `crates/bistro_demo/src/capture_plan.rs` (the file format, checked
before the window opens), `crates/bistro_demo/src/capture.rs` (the run and
determinism mode), `xtask/src/fidelity.rs` (the comparison).

## The plan file

TOML. Top-level keys, all optional:

| Key | Default | Meaning |
| --- | --- | --- |
| `deterministic` | `false` | Determinism mode (below). `BISTRO_DETERMINISTIC=1` turns it on too |
| `output` | none | `[width, height]` in physical pixels: the window's size, and so the screenshots'. See "Output size" |
| `fullscreen` | `true` | Borderless fullscreen at the monitor's size. `false`: a window, of `output` if given (below the desktop's work area only) |
| `exclusive` | `false` | Allows an `output` the monitor is not: exclusive fullscreen, a display mode switch that only NVIDIA on Vulkan has survived (see "Output size"). Without it such an `output` stops the plan |
| `hide_ui` | `true` | Hide the menu bar (`H`) and the performance overlay (`F1`), which would be in the screenshots |
| `exposure` | `"fixed"` | `"metered"` meters each camera with auto exposure and freezes it (see "Exposure"); `metering = { ... }` sets how |
| `exposure_from` | none | With metered exposure: another run's `.jsonl`, whose metered EV100 per camera is taken instead of metering (see "Exposure") |
| `strict` | `false` | A setting this machine cannot run fails the plan (exit 3) instead of being set and recorded as not running; so does an upscaler that failed at run time |
| `reference` | none | `"pathtraced"`: every capture is the path-traced Solari reference (see "Path-traced reference"). Needs `deterministic = true` |
| `reference_samples` | `4096` | With `reference`: the samples per pixel every `settle` waits for (a settle's `samples` overrides it) |
| `reference_max_seconds` | `3600` | With `reference`: the longest a settle waits for them; a settle cut short is recorded `converged: false` |
| `warmup_seconds` | `10` | Seconds after the scene is ready to render (the loading screen's readiness: files loaded, scenes placed, uploads done, pipelines compiled, the street's reflections taken, 10 calm frames; see `docs/bistro.md`, "Loading screen") before the first step: upscaler history and exposure settle |
| `out` | `<plan>.jsonl` next to the plan | Where the lines go (relative to the plan). `BISTRO_PLAN_OUT` wins |
| `screenshots` | `<out without .jsonl>/` | The folder for `<capture name>.png` (relative to the plan) |
| `[defaults]` | | What `settle`, `capture` and `matrix` steps leave out: `settle_frames` (60), `settle_seconds` (1.0), `settle_max_seconds` (30), `settle_until_stable` (false), `settle_stable_threshold` (0.05), `capture_frames` (240) |
| `[[step]]` | | The steps, in order. At least one capture |

The output file is **emptied when the plan starts**: one run, one file.

Each `[[step]]` is exactly one of `set`, `settle`, `capture` or `matrix`.
Unknown keys are errors, and every mistake in the file is reported at once,
with its step number, before the window opens (exit code 2).

### `set`

Changes settings; what it leaves out stays as it is. Every key is optional:

| Key | Values | Same path as |
| --- | --- | --- |
| `camera` | `0` to `6`: Bookshop, Courtyard, Le Paris Club, Terrace, Archway, Bar, Dining room (5 and 6 are inside and missing with `BISTRO_NO_INTERIOR`: the step fails) | The Static camera row: the camera jumps there, a `CameraCut` resets TAA and upscaler history, free movement stops |
| `ao` | `cortao`, `vbao` (`gtao`), `cacao`, `hbao`, `off` | `O` / the Ambient occlusion row (`BISTRO_AO` names) |
| `upscaler` | `off`, `fsr1`, `fsr31` (`fsr`), `fsr4`, `xess`, `dlss`, `metalfx` | `U` / the Anti-aliasing row (`BISTRO_UPSCALER` names) |
| `quality` | `native`, `quality`, `balanced`, `performance`, `ultra` | `Y` / the Upscaler quality row (`BISTRO_QUALITY` names) |
| `lighting` | `raster`, `solari` | `L` / the Lighting row |
| `solari_denoiser` (`denoiser`) | `none`, `svgf`, `dlss-rr`, `metalfx-denoiser` | The Denoiser row: it also sets ReSTIR to the denoiser's measured default, unless the same `set` gives `solari_restir` |
| `solari_restir` (`restir`) | `true`, `false` | The ReSTIR row |
| `present` | `vsync`, `relaxed`, `mailbox`, `immediate` | The VSync row (`BISTRO_PRESENT` names); the window follows it live |
| `auto_exposure` | `true`, `false` | The Auto exposure row |
| `time_hours` | `0` to `24` | The day/night clock held at that hour on the default arc, clock stopped: how the tour holds the sky |

Under DLSS Ray Reconstruction or the MetalFX denoiser the denoiser upscales
in the upscaler's place: any `upscaler` other than `off` means "scaled, at
`quality`", `off` means full resolution (`bevy_render_targets`'
`effective_upscaler`).

### `settle`

```toml
[[step]]
settle = { frames = 90, seconds = 1.5, until_stable = true, max_seconds = 20 }
```

Waits until at least `frames` frames **and** `seconds` seconds have passed,
and the street's reflection cubemap is finished (it is retaken when the light
changes; not waited for under Solari, which has no use for it). Let TAA,
upscalers and denoisers converge after a change or a camera cut.

With `until_stable = true` it also waits for the picture to stop changing,
instead of guessing seconds: every 0.25 s the frame is read back from the GPU
(as a screenshot, not saved) and averaged into 32 x 18 blocks of luma; when
the mean change of the blocks from one sample to the next stays under
`stable_threshold` (default 0.05 8-bit levels) four times in a row, a
second, the picture is still. Noise that the temporal techniques leave
(CORTAO's rotation, TAA jitter) averages out in a block; a change of light
or exposure does not. Reading the frames back costs a little GPU time while
settling, never while measuring.

Nothing is waited for longer than `max_seconds`. A settle cut short by it is
recorded: the capture's `converged` is `false` and the log warns. Every key
falls back to `[defaults]` (`settle_frames`, `settle_seconds`,
`settle_max_seconds`, `settle_until_stable`, `settle_stable_threshold`).
The line of the next capture records what was waited (`settled`). A
`capture` right after a `set` is allowed but warned about.

The example plans settle `until_stable` after every camera change.

In a plan with `reference = "pathtraced"` a settle also waits for the path
tracer's average to have `samples` samples per pixel (default
`reference_samples`), at most `reference_max_seconds`: `settle = { samples =
8192 }`. `samples` is an error in any other plan.

### `capture`

```toml
[[step]]
capture = { name = "cam2-fsr31-quality", frames = 240 }
```

Measures `frames` frames (the frame times, as the bench does), then saves a
screenshot of the demo's own frame (read back from the GPU, the same code
as F12 and the bench screenshot) to `<screenshots>/<name>.png` and appends a
line. `name` is a file name (letters, digits, `-`, `_`, `.`), unique in the
plan (case-insensitively): screenshots are paired between runs by it.

### `matrix`

Every combination of lists of settings, each expanded into a `set` (all the
lists' values), a `settle` and a `capture`:

```toml
[[step]]
[step.matrix]
camera = [0, 1, 2, 3, 4, 5, 6]
upscaler = ["fsr31", "xess", "dlss"]
quality = ["quality", "performance"]
ao = ["cortao"]                         # a list of one is a fixed value
name = "{upscaler}-{quality}-cam{camera}"
settle = { frames = 90 }                # optional, from [defaults]
capture_frames = 240                    # optional, from [defaults]
```

- Lists: `camera`, `lighting`, `solari_denoiser` (`denoiser`),
  `solari_restir` (`restir`), `ao`, `upscaler`, `quality`, `auto_exposure`,
  `present`, `time_hours`, with the values of `set`. Always lists.
- Order: the first list in that order changes slowest, the last fastest.
  With `camera` in the matrix every capture starts with a camera cut, so every
  capture has the same history behind it: exactly what its settle gives.
- `name`: `{camera}`, `{ao}`, `{upscaler}`, `{quality}`, `{lighting}`,
  `{denoiser}`, `{restir}`, `{auto_exposure}`, `{present}`, `{time_hours}`
  stand for the values (booleans as `on`/`off`). Without a `name`, the values
  of the lists with more than one value are joined: `cam3-fsr31-quality`.
- At most 10,000 combinations per matrix.

The quality makes no difference with `upscaler = "off"`, so put the native
reference in a matrix of its own rather than crossing `off` with qualities
(see `scripts/plans/raster-fidelity.toml`).

## What runs, and what is recorded

A setting the machine cannot run (DLSS on AMD, Solari without ray queries,
FSR 4 without its runtime) is **set anyway** and recorded as not running,
as when the demo starts with it from a `BISTRO_*` variable: the menus show
the same. The line then says what ran instead and why. `strict = true`
stops the plan instead.

Each capture appends one JSON line: the bench's line (`bench.rs`, the same
function) and the plan's fields.

From the bench: `label` (the capture name), `demo_version`,
`timestamp_unix`, `os`, `kernel`, `cpu`, `cpu_cores`, `memory`, `adapter`,
`backend`, `driver`, `driver_version`, `output` (the window's physical size,
`[w,h]`), `present`, `ao`, `lighting`, `solari_restir`, `solari_denoiser`,
`upscaler_requested`, `quality`, `upscaler_running`, `viewport` (the camera's
viewport: the output size; the upscaler's render size is not recorded),
`upscaler_unavailable`, `upscaler_failed`, `xess_version`,
`fsr_provider`, `frames`, `mean_ms`, `fps`, `p50_ms`, `p95_ms`, `p99_ms`,
`fps_1pct_low`, `max_ms`, `frame_ms` (with `BISTRO_BENCH_FRAMES=1`), `gpu_ms`
and `gpu_total_ms` (with `BISTRO_GPU_TIMINGS=1`), `cpu_ms`, `cpu_phases`,
`lighting_running`, `solari_denoiser_running`, `solari_denoiser_unavailable`.

From the plan: `step` (the capture name), `step_index` (in the expanded
plan, from 1), `capture_index`, `plan`, `run_started_unix_ms`, `requested`
(every setting the plan asked for so far, in the plan's names),
`deterministic`, `output_requested`, `window_mode` (the window as the line is
written: its mode as Bevy has it and its size, e.g. `borderless fullscreen,
3840x2160`; where winit fell back from exclusive to borderless, Bevy still
says exclusive, the size is the truth), `window_mode_requested` (what the plan
set up: `borderless fullscreen`, `exclusive fullscreen 1920x1080 at 60.000 Hz,
32 bit`, `windowed 1920x1080`...), `blank_frame` (the screenshot is black
or one flat colour: block luma mean under 1, or blocks within half a level;
the log warns, and a strict plan stops), `camera` and `camera_name`, `settled`
(`frames`, `seconds`, `reflections`: whether the street's cubemap was
finished, `converged`, and with `until_stable` an `until_stable` object:
`still`, `samples`, the last `changes` between samples and `luma_first`,
`luma_last`, block-luma means in 8-bit levels), `converged` (also at the top
level: `false` when `max_seconds` cut the settle short; compare such a
capture with care), `lighting_unavailable`, `ao_running` or
`ao_unavailable`, `auto_exposure`, `time_hours`, `day_cycle`,
`clouds_frozen`, `screenshot` (absolute path, or `null` if it was not
written within 10 s) and `luma_mean` (the screenshot's mean luma, 8-bit
levels), `gpu_memory_mib` (`used`, `budget`, `available`, `source`, where the
graphics API reports a budget) and, while the GPU memory gate refuses
something, `gpu_memory_refused` (each refused change and its reason;
[gpu-memory.md](gpu-memory.md)). A setting that does not fit in GPU memory is
set anyway and reported unavailable with its reason, as one the GPU cannot
run; a strict plan stops on it.

Each line is also printed as `CAPTURE {...}`; the end as `PLAN done`.

### Exit codes

- `0`: every step ran.
- `2`: the plan does not read or is invalid (before the window opens), or a
  bench variable (`BISTRO_BENCH_SECONDS`, `BISTRO_BENCH_MOTION=tour`,
  `--benchmark`) is set alongside.
- `3`: a step could not be carried out: a camera that is not in the scene,
  a strict plan's setting that cannot run, an `output` the monitor is not
  without `exclusive = true`, or no video mode for it, the window not at
  `output` after 10 s, a line that could not be written, a strict plan's
  blank frame or window that stays wrong; and whatever else stops a plan:
  a rendering error (the swapchain refusing an exclusive mode, a surface
  lost on the mode change: the plan replaces Bevy's render error handler),
  a panic (a hook prints the panic, then exits 3), or no frame for 60 s;
  and a scene that is not ready to render within `BISTRO_READY_TIMEOUT`
  seconds (120 by default): the message names what was still pending
  ("error: BISTRO_PLAN step 1: the scene was not ready to render after
  120 s, still pending: pipelines (2140 ready, 12 compiling)").

A plan never hangs once it is over: if the app has not quit 10 s after the
plan asked it to (seen on macOS after a failed fullscreen request), the
process exits with the plan's code. Before 2026-12-10 the demo's `main`
dropped the app's exit code, and a failed plan could exit 0.

Frames are presented without vsync and without the FPS limit while a plan
runs (the VSync and FPS limit rows are set as the plan starts), as a
benchmark does, unless `BISTRO_PRESENT` is set or a step sets `present`.

## Exposure

`exposure` (plan level) says how the camera is exposed:

- `"fixed"` (the default): the camera's exposure as the demo starts
  (`BISTRO_EXPOSURE`, or the day clock's with `time_hours`), auto exposure as
  the steps set it (off in determinism mode). Interiors are dark: the
  exposure is the street's by day (the bar's block luma is about 7.5 of 255).
- `"metered"`: on every camera (or hour, `time_hours`) the plan goes to for
  the first time, the demo meters it, then freezes the result:
  1. the camera is put in the metering state: `metering.set`, by default
     raster lighting, no upscaler, CORTAO (on top of what the plan has set);
  2. from the exposure the plan started with (or the day clock's), the
     demo's auto exposure runs, adapting `metering.speed` stops a second
     (default 6; Bevy's own is 1 to 3);
  3. every frame auto exposure works out a *target* from that frame's
     picture alone (its luminance histogram, the darkest and brightest tenth
     left out, then the demo's compensation curve) and moves its exposure
     towards it at `metering.speed`. The target is read back from the GPU (a
     `bevy_post_process` patch, `AutoExposureReadings`), not the exposure:
     where the exposure has got to when sampling stops depends on the frame
     rate, the target does not. Readings are averaged over the newest second
     (at least 8 readings); when the mean of the window's newer half is
     within `metering.stable_threshold` stops (default 0.005) of the older
     half's, and the street's reflection cubemap is the one for this
     exposure (metering puts the camera back to its starting exposure, and
     the street probe takes a new cubemap for that after a rest of up to
     2 s; readings before it is in do not count), the window's mean is
     taken. After `metering.max_seconds` (default 20) the newest window is
     taken as it is. Auto exposure adds that many stops, so the camera's
     `Exposure::ev100` is lowered by it. Noise (TAA jitter, CORTAO's
     rotation, a mean that sits on a step of the compensation curve's
     256-entry table) averages out in the window; a picture still settling
     does not, and is waited out;
  4. auto exposure goes off, the exposure is held there (the day clock does
     not move it), and the camera is put back in the state the plan asked
     for, from a camera cut. The plan's next `settle` follows.

  Every state captured at that camera (upscalers, qualities, AO techniques,
  Solari) then has the same exposure. Going back to a camera metered before
  takes its exposure again without metering. A step cannot turn
  `auto_exposure` on in a metered plan.

```toml
exposure = "metered"
metering = { max_seconds = 20, stable_threshold = 0.005, speed = 6, set = { ao = "cortao" } }
```

Each line records `exposure_ev100` (the camera's exposure while it was
captured), `exposure_mode` (`metered`, `fixed`, or `auto` when auto exposure
ran) and `exposure_plan`. The first line after a metering has `metering`:
`camera`, `ev100`, `from_ev100`, `auto_exposure_stops` (the stops taken),
`target_stops` (the same: they come from the target), `target_drift` (the
newer half's mean less the older half's, in stops), `window_readings` and
`window_seconds` (the window averaged), `adapted_stops` (where the exposure
itself had got to in the last reading: not used, for comparison),
`seconds`, `frames`, `samples` (frames read back), `last_samples` (the last
five targets), `converged` (`false` when `max_seconds` was up: the log
warns), `cached` (`true` when taken from an earlier metering, or from
`exposure_from`, then with `from_run`).

Two runs metering the same camera, in separate processes and at any frame
rate, freeze the same EV100 to within about `stable_threshold`, as long as
the picture they meter is the same. Metering used to take the exposure
itself once it moved less than `stable_threshold` between 0.25 s samples,
four times in a row; at 45 fps two runs of the same cameras differed by up
to 0.66 stops.

`exposure_from = "<another run>.jsonl"` (relative to the plan) takes the
exposures that run metered (its lines' `exposure_ev100`, by camera and
`time_hours`) instead of metering again: this run's captures there are at
exactly the same EV100, to the 0.001 stop the lines keep. Cameras that run
did not meter are metered as usual. Use it to make a reference for an
existing run (see "Path-traced reference").

## Path-traced reference

`reference = "pathtraced"` makes every capture of the plan the ground truth
for Solari: `bevy_solari`'s path tracer, converged, under the lighting inputs
Solari has. `xtask fidelity <reference run> <Solari run> --by-camera` then
compares every Solari configuration with the reference of its camera
(`scripts/plans/solari-reference.toml` is the reference for
`scripts/plans/solari.toml`). `BISTRO_SOLARI_REFERENCE=1` shows the same
picture in any run while the Lighting row is on Solari (without a plan
nothing counts the samples for you; the log says when an average starts
again). The code is `crates/bistro_demo/src/solari_reference.rs`.

What the plan holds:

- From the first frame the camera is in Solari's state: lighting `solari`,
  denoiser `none`, upscaler `off` (`requested` says so). A step can set only
  `camera`, `time_hours`, `present` and `auto_exposure = false`; the plan
  needs `deterministic = true`. Where Solari cannot run the plan stops
  (exit 3) instead of capturing rasterised pictures as a reference.
- Solari's real-time pass is not run (`bevy_render_targets::SolariLightingOff`
  keeps the camera set up for Solari without it), so neither is a denoiser;
  AO is off under Solari anyway; TAA and its jitter are taken off the camera.
- After the main pass the path tracer adds one sample per pixel and frame to
  an `rgba32float` average, which replaces the picture wherever the depth
  prepass has a surface. Bloom and tonemapping follow, as for any picture.
- The average starts again when anything it depends on changes: the camera
  (a cut), its projection or size, the exposure, a directional light (the sun,
  the moon), the environment light, or the scene (a mesh joining or leaving
  the raytraced scene, a material changing: the average then waits 90 frames
  for the acceleration structure, as the AO reference does). Nothing else
  moves in determinism mode: the day clock and the clouds are stopped, auto
  exposure is off, and the path tracer's own jitter is seeded by the sample
  count, not the frame. TAA's jitter is gone with TAA. The log says why an
  average started (`Solari reference: a new average (camera)`).
- `exposure = "metered"` works as in any plan and meters the same state
  (raster, native, CORTAO by default): the path tracer is off while auto
  exposure meters, and starts from a cut when it is done, so a reference run
  freezes the same EV100 per camera as a Solari run with the same `metering`
  to within the metering's own repeatability (both start from the same
  exposure and stop on the same criterion; the lines' `exposure_ev100` show
  it). To have exactly the Solari run's exposures, give its lines:
  `exposure_from = "solari.jsonl"`; the path tracer then never stops.

Each line adds `reference` (`"pathtraced"`), `reference_samples` (samples per
pixel in the average as the screenshot is asked for; the frame read back has
one or two more), `reference_seconds` (since the average started: the time
it took), `reference_samples_wanted`, `reference_converged` (`false` when
`reference_max_seconds` was up) and `reference_resets` (averages started so
far in the run), and `settled.reference` the same for the settle. A capture's
own `frames` add samples too: the example plan measures one.

### What matches Solari's picture, and what cannot

The path tracer reads the scene through the same bindings as Solari's
real-time pass (`RaytracingSceneBindings`), so these are the same by
construction: the meshes in the raytraced scene (`SolariSceneRules` as for
Solari: cut-out leaves out, glass and transmissive surfaces out), their
materials as the demo stages them for Solari (lamp glass and bulbs emitting
x2000, signs x150), the sun and the moon (directional lights),
the environment light (the atmosphere's cubemap at
intensity 0.35, sampled at mip 0 by both), emission as radiance times the
camera's exposure, and the exposure itself (the frozen EV100). Point and spot
lights light nothing in either. The sky is the same pixels: where the depth
prepass has no surface the rasterised sky (Bevy's atmosphere and the cloud
dome) is kept, which is also what Solari's picture shows there.

What differs, and why a comparison with Solari needs care there:

- **Primary visibility.** Solari lights the rasterised G-buffer; the path
  tracer traces its first ray from the camera. Whatever is rasterised but not
  in the raytraced scene is missing from the reference: cut-out foliage
  (Bistro's leaves and hedges: Solari shows them, lit by its rays; the
  reference sees through them, to the scene or the environment map), and any
  mesh `bevy_render_targets` could not give Solari (vertex colours,
  skinning).
- **Glass and blended surfaces** (window panes, the lamp glass' blending)
  are drawn forward over Solari's picture, lit by the rasteriser (the 77
  point lights included) and refracting a copy of the picture. In the
  reference the average replaces them: windows are open holes. Lamp glass is
  in the raytraced scene as a light, so it is there, opaque and emitting.
- **Anti-aliasing.** The reference box-filters each pixel (one random point in
  it per sample); Solari's picture is TAA's or an upscaler's resolve.

So the fair measure of Solari's lighting is on opaque surfaces: the Bar
(camera 5) is mostly that; outside, mask or discount the trees, hedges and
windows (the FLIP heatmaps, `--heatmaps`, show where).

## Determinism

`deterministic = true` (or `BISTRO_DETERMINISTIC=1`, which works for any run,
with or without a plan) is applied once, as the scene's switches exist:

- the day clock stops (`DayNight::running`): the time of day stays where it
  starts, `BISTRO_TIME_HOURS` with `BISTRO_DAY_NIGHT=1`, else the sun's
  sliders (`BISTRO_SUN_AZIMUTH`, `BISTRO_SUN_ELEVATION`). A step's
  `time_hours` holds the sky at another hour;
- the camera tour stops (`BISTRO_TOUR`, `T`);
- the clouds stop drifting and evolving, at their starting place, so every
  run shows the same sky (`Clouds::freeze`);
- auto exposure is off (it follows what the camera saw in the frames
  before), unless `BISTRO_AUTO_EXPOSURE=1` or a step's `auto_exposure`.
  It is on for the first frames and taken off then; until the
  `bevy_post_process` patch (2026-12-09, `patches/README.md`) Bevy 0.20.1
  went on adapting after that, and a cut into the bar brightened for ten
  seconds (by about a third on the BC-250 run of 2026-12-09, which was
  taken for the reflection probe settling: it was this);
- the camera is static: free movement off, as on a static camera.

The rest is up to the plan: `[defaults]` and matrices put the same settle
behind every capture, and camera cuts reset history.

What it does not make identical, and why a comparison needs thresholds:

- Temporal noise is seeded by the frame counter: CORTAO's rotation, TAA and
  upscaler jitter, the clouds' ray offset under a temporal resolve. Runs
  reach a capture at different frame counts, so the converged noise differs
  a little. It is what those techniques need to converge.
- GPUs, drivers and APIs round differently; vendor upscalers differ by
  design.
- Frame times vary with everything else on the machine.

## Output size

Screenshots from different GPUs compare pixel for pixel only at the same
size. `output = [w, h]` asks for it, and every line records `output` (what
the window really had) next to `output_requested`, and `output_mismatch`
(`true` when they differ).

- **The monitor has that size**: borderless fullscreen on the primary
  monitor (as `BISTRO_FULLSCREEN` and Alt+Enter). Nothing changes on the
  display. The default, and the only case that works on every GPU and API
  tried (NVIDIA, AMD, Intel; Vulkan and Direct3D 12; Metal): run at the
  monitor's native size.
- **It does not**: the plan stops (exit 3) and says the monitor's size,
  unless it opts in with `exclusive = true`: then exclusive fullscreen on the
  primary monitor in a video
  mode of exactly that size (Bevy 0.20.1's
  `WindowMode::Fullscreen(MonitorSelection::Primary,
  VideoModeSelection::Specific(..))`), at the monitor's current refresh
  rate if it offers one at that size, else the highest, and the deepest
  colour. The display switches mode for the run. Only NVIDIA on Vulkan has
  been seen to survive it: NVIDIA on Direct3D 12 failed to create the
  swapchain (`DXGI_ERROR_INVALID_CALL`, 0x887A0001), AMD on Vulkan lost the
  surface ("Surface is not configured for presentation"), an A18 Pro had no
  such mode. Each of those now stops the plan with exit 3 and a message
  (see "Exit codes"). There is no fallback: borderless fullscreen is always
  the monitor's own size, not the output.
- **No mode of that size**: the plan stops (exit 3) and names the sizes the
  monitor has.
- **No monitor known** (a Wayland session: winit reports none there): after
  3 s the window goes borderless fullscreen on the monitor it is on, at that
  monitor's own size, which is then checked against `output`. Set `output`
  to the panel's native size. Under Wayland that is the only size a plan can
  have: no exclusive modes, and no monitor list to choose from. For other
  sizes run under X11 or Xwayland (`WAYLAND_DISPLAY` unset).
- `fullscreen = false`: a window of that many pixels (the demo's scale
  factor is overridden to 1). Only below the desktop's work area: a window
  cannot be as large as the screen less its taskbars and panels (2560x1440
  on a desktop with a 69-pixel panel gives 2560x1371), so a windowed plan at
  the native size waits 10 s and stops. Use fullscreen for the native size.

After asking, the plan waits up to 10 s for the window to have the size and
stops (exit 3) if it does not, saying why where it can.

**Before every capture** the window is checked again: its size must still be
`output` and its mode the one it was given. A compositor can take
fullscreen away mid-run (seen under GNOME Wayland: captures at 1600x863 and
2560x1371 between ones at 2560x1440). Then the window is asked for again,
and the capture waits until it is right for a second and 30 frames (at most
10 s). The line records it as `window_reasserted` (`was`, `fixed`). If it
is still wrong, the capture is taken and marked `output_mismatch: true`, or
with `strict = true` the plan stops (exit 3).

Limits:

- Exclusive fullscreen is a mode switch: some displays and drivers scale
  the picture or take seconds to settle, and Windows refuses mode switches
  while the screen saver runs. Wayland has no exclusive fullscreen.
  Exclusive mode has not been tried on macOS. Prefer a monitor whose native
  size is the output.
- The refresh rate changes with the mode, which matters for vsync timings
  (plans present without vsync by default).
- Rendering into a fixed-size offscreen target and showing it scaled in a
  borderless window would make the output independent of the monitor, but
  the upscalers, TAA and the screenshot all work on the window's surface in
  this demo; that is not done.
- The window must stay on the primary monitor.

## Comparing runs: `cargo xtask fidelity`

```text
cargo xtask fidelity <reference dir|jsonl> <candidate dir|jsonl>
    [--out report.md] [--csv report.csv] [--heatmaps <dir>] [--ppd <pixels per degree>]
    [--min-psnr <dB>] [--min-ssim <0..1>] [--max-mean-delta-e <dE>]
    [--max-p99-delta-e <dE>] [--max-delta-e <dE>] [--max-flip <0..1>] [--jobs <n>]
    [--by-camera [--reference-name <name with {camera}>]]
```

- Inputs: a run's `.jsonl`, or a folder: its `*.jsonl` files are read, or,
  without any, its `*.png` files (named after the step). Screenshots are
  found where the line says, else next to the lines (`<jsonl stem>/<name>.png`,
  `<name>.png`): a run copied from another machine works.
- Pairs by step name (`step`, else `label`, so bench lines work too). Names
  in only one run are listed.
- `--by-camera` pairs every candidate capture with the reference run's
  capture of the same camera instead (the line's `camera`, else a name that
  ends in `cam<N>`): one ground-truth run (the path-traced reference, the
  ray-traced AO reference) against every state of another run. The reference
  run must have one capture per camera, or `--reference-name
  pathtraced-cam{camera}` picks one among several. The report's rows read
  `<candidate> vs <reference>`; the CSV's `name` is the candidate's and
  `reference_name` the reference's; heatmaps are named after the candidate.
  This replaces relabelling a reference run's lines to the candidates' names
  (`mkref.py`, used for the AO reference comparisons of 2026-12-07).
- Per pair, on 8-bit sRGB:
  - **PSNR** over RGB, in dB (`inf` when identical);
  - **SSIM** of the luma (Rec. 601), Gaussian window 11, sigma 1.5,
    K1 = 0.01, K2 = 0.03 (1 when identical);
  - **CIEDE2000** after sRGB -> CIELAB (D65): mean, 99th percentile, max,
    and the share of pixels over 2.3 (a just noticeable difference);
  - **FLIP** (NVIDIA's perceptual difference, LDR, mean, 0 to 1) through
    `flip-rs`, a pure-Rust port, at 67 pixels per degree by default (a 0.7 m
    wide 4K monitor seen from 0.7 m; `--ppd` for another viewing distance).
    `--heatmaps <dir>` saves each pair's FLIP error map as
    `<name>.flip.png`.
- Writes a CSV of every pair (`--csv`, default the report's name with `.csv`)
  with both runs' FPS and running upscaler, and a Markdown report (`--out`,
  default `fidelity-report.md`): both machines, the thresholds, the flagged
  pairs, all pairs, the unpaired names.
- Flags a pair outside any threshold given, or whose pictures differ in size
  or do not read, and always a pair where either picture is blank (black, or
  luma within half a level everywhere: `reference blank`, `candidate
  blank`), which no threshold would show as clearly. Exit code 1 when a pair
  is flagged, 0 otherwise.

## Example plans

In `scripts/plans/`; each is checked by a unit test.

- `smoke.toml`: one capture, camera 0, native: does the run work here?
- `raster-fidelity.toml`: all seven cameras at native resolution (the
  reference); every upscaler at every quality; every other AO technique. 245
  captures.
- `solari.toml`: raster against Solari, each denoiser, ReSTIR on and off,
  with and without an upscaler, on three cameras.
- `solari-reference.toml`: the path-traced reference of the same three
  cameras, for `xtask fidelity <it> <solari run> --by-camera`.

A minimal plan:

```toml
deterministic = true
exposure = "metered"
output = [3840, 2160]   # the monitor's native size

[[step]]
set = { camera = 2, lighting = "raster", ao = "cortao", upscaler = "dlss", quality = "performance" }

[[step]]
settle = { frames = 90, seconds = 1.5, until_stable = true, max_seconds = 20 }

[[step]]
capture = { name = "paris-dlss-perf", frames = 300 }
```
