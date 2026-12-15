# The demo

`demo` (`crates/demo`, `demo.exe`) is the application that shows the render
targets on real scenes. It opens on a main menu that lists the scene packs it
finds; a pack is opened from there, or at start with `--scene <pack id>`. The
repository ships one pack, the Proving Ground (`assets/packs/proving-ground`),
a test ground that the main menu lists only with `--debug` or `BRT_DEBUG=1`
and that opens by name at any time. Official scene packs are installed beside
it (see [`packs.md`](packs.md)). This document covers the demo's builds,
settings, keys and environment variables.

## One bundle, vendor-neutral by default

`demo`'s default features are `upscaling` + `dxc` + `fsr4` + `xess` +
`solari`. An AMD or Intel checkout gets FSR 3.1/4 and XeSS on DX12, and FSR 3.1 on
Vulkan, without downloading the NVIDIA SDK. The vendor DLLs are not in the
repository. On Windows x64 the default build provisions the pinned FSR 4 and
XeSS runtimes into `target/vendor-runtimes/` (`auto-install`, see
[`fsr4.md`](fsr4.md) and [`xess.md`](xess.md)), where the demo finds them.
`vendor/README.md` says how to get them by hand and stage them with
`scripts/stage_vendor_runtimes.ps1`. A single build contains:

- AO: CORTAO, Bevy VBAO, CACAO, HBAO, Off
- Upscaler: Off, FSR 1, FSR 3.1, FSR 4 (DX12), XeSS (DX12, and Vulkan on Windows)
- Quality: Native AA, Quality, Balanced, Performance, Ultra Performance
- TAA when no upscaler is active

DLSS and DLSS frame generation remain available in the `full` build:

```powershell
cargo run -p demo --release --features full
```

```powershell
# Build the development build and start it as a player would: launcher first
play.cmd
```

`play.cmd` (`scripts/play.ps1`) builds `demo` with `dev-api,full` and the
launcher, sets `BEVY_ASSET_ROOT` to the workspace root, and starts the
launcher, where the GPU and the graphics API are picked. The demo then opens
on the main menu. `cargo run -p demo` starts the demo directly; set
`$env:BRT_SCENE = "<pack id>"` (or pass `--scene <pack id>`) to open on a
pack, and `$env:WGPU_BACKEND = "dx12"` to use DX12.

`dxc` enables Bevy's statically-linked DXC, which lets FSR's subgroup shaders
compile on DX12. The default build does not enable DLSS. `full` adds DLSS; its
SDK is downloaded under `target/` at build time. See
[`shipping.md`](shipping.md).

Other builds:

```powershell
# FSR only, no DXC (FSR falls back to off on DX12)
cargo run -p demo --release --no-default-features --features upscaling

# AO only, no upscaler
cargo run -p demo --release --no-default-features
```

## Controls

| Input | Action |
| --- | --- |
| `O` | Cycle AO: CORTAO -> VBAO -> CACAO -> HBAO -> Off (gathered: see "Applying settings") |
| `U` | Cycle upscaler: Off -> FSR 1 -> FSR 3.1 -> FSR 4 -> DLSS -> XeSS -> MetalFX (gathered) |
| `Y` | Cycle upscaler quality (gathered) |
| `F` | Toggle frame generation (gathered) |
| `1` / `2` / `3` | The shown pack's first three static cameras (its `[[camera]]` entries, in order) |
| `N` | Day to night or back: the sun goes from the scene's day (its `[sun]`) to its night (`[sun.night]`, or 20 degrees under the horizon nearest it) over 16 seconds, swinging round and sinking together, while the clouds speed up to twenty times their pace and settle again; a pack can author all of it ([`packs.md`](packs.md)). The Scene menu's **Go to night / Go to day** button does the same |
| `L` | Switch the lighting: Raster <-> Solari (raytraced; only where it can run, see Solari below; gathered) |
| `H` | Hide/show the menu bar |
| `F1` | Hide/show the performance overlay (the Debug menu's **Performance overlay** row) |
| `F12` | Save a screenshot (see Benchmark mode for where) |
| `Alt+Enter` | Toggle borderless fullscreen / windowed, at once, on the main menu too |
| `Alt+F` | Cycle Static -> Walk -> Fly -> Walk; from a static camera the first press enters Walk |
| `Esc` | Esc menu: Resume, Run benchmark, Main menu or Quit to desktop. Releases the mouse; Resume returns to the previous camera mode. Main menu is the only way out of the scene to another demo |
| Mouse + WASD/QE | Free camera (hold right mouse to grab the cursor) |
| Menu bar | A heading opens its menu: one row per setting with `<` `>` arrows, and sliders; wheel scrolls |

CLI arguments are deliberately limited to startup/immutable choices:
`--backend`, `--width`/`--height`, `--benchmark`, `--debug`, `--scene <pack>`,
`--install <pack>`, `--low-end` and `--lock <names>`. `--scene` names the pack
to open on (`--scene proving-ground`); `--debug` lists the Proving Ground in
the main menu; `--install` and `--low-end` are in [`packs.md`](packs.md). `--lock` names
render targets this run does
not offer, e.g. `--lock dlss,solari,framegen` (see "Locking targets out" in the
README). Everything that can be changed while running is in the menus; it does not need a CLI flag. Run `cargo run -p demo --release --
--help` for the short list.

The **menu bar (top centre)** holds every setting, in five menus: General, Scene, Graphics, Display and Debug. A heading opens its menu under it and
closes the one that was open; a second press closes it. All menus are closed
at the start (`BRT_MENU=graphics`, or another menu's name, opens one, for
screenshots). Each setting is one row, as in a game's settings menu. Its name
is on the left and its value between two arrows on the right
(`Anti-aliasing (U)   < FSR 3.1 >`). The arrows, and a click on the value,
step through the values and go round at the ends.

**Only what this run can use is listed.** The rows read
`RendererCapabilities`, so a value appears when the GPU, the driver and the
graphics API have it and the application has not locked it. On the
RX 6850M XT under Vulkan the anti-aliasing row goes TAA, FSR 1, FSR 3.1, XeSS
and has no DLSS or MetalFX. Under DX12 FSR 4 joins it. On the RTX 3050 Ti DLSS
does. A row with nothing to choose is not shown at all (the Lighting row on
the Iris Xe, frame generation with an upscaler that has none). A value that
was asked for from outside and cannot run (`BRT_UPSCALER=dlss` on an AMD
GPU) is not shown either. The row shows what runs in its place (`TAA`), and a
line under it says in orange what was asked for and why it is not running.
Nothing else is put in its place.

Values are the technique's name and nothing more (`TAA`, `FSR 3.1`, `VBAO`,
`Solari`).

| Menu | Rows |
| --- | --- |
| General | **Camera mode** (Static, Walk, Fly), **Static camera** (the shown pack's cameras), and the keys |
| Scene | **Day cycle**, the **Go to night / Go to day** button and **Auto exposure** (see "Auto exposure"). Sliders for sun intensity, azimuth and elevation, time of day, sun orbit and noon elevation (see "Sky, day/night, and moon"), ambient brightness, IBL intensity and exposure. **Lamps** (the practical point lights), **Weather** (Clear, Overcast, Drizzle, Rain, Storm, Fog), **Scatter detail**, **Clouds**, **Cloud shade** (clouds dim the sun; off by default) and the cloud cover slider. **WATER**, while the scene has a sheet of water that does not fill ([`water.md`](water.md)): the **Reflections** and **Shore** rows, and sliders for reflection, foam, edge foam, edge foam depth, shore foam, ripples, ripple length, swell, swell length, chop and clarity, which change every such sheet at once and start from what the scene's pack gave it |
| Graphics | **Depth of field**, **Motion blur**, **Haze**, **Vignette** and **Warm grade** (the camera's effects). **Anti-aliasing** (TAA, then the upscalers from FSR 1 up), **Upscaler quality**, **Frame generation**. **Ambient occlusion** with the selected technique's quality and resolution rows and sliders. **Lighting** (Raster, Solari), and with Solari **Denoiser** (Off, SVGF, DLSS RR, MetalFX Denoiser: those this GPU runs) and **ReSTIR**. **Sun shadows**, **Shadow quality**, **Contact shadows**. **Lamp light range**, **Lamp shadows**, **Cloud quality**, **Translucency** (leaves and curtains let light through; off by default), and sliders for reflection resolution and bloom |
| Display | **Window** (Windowed, Fullscreen; `Alt+Enter`), **VSync** (On, Off), **FPS limit** (Off, 30, 60, 90, 120, 144, 165, 240) |
| Debug | **Performance overlay** (`F1`) and **Position readout**. Passes switched off to see what each adds: **Bloom**, **Glass transmission** (without it a pane is black), **Street reflections** (the cubemap of a pack's `[probe]`; without it the scene has the sky's light only), **CORTAO buffer** (Picture, Occlusion, Bent normals; while CORTAO runs). They are not settings: the scene is meant to be seen with every pass on |

With Solari the Ambient occlusion rows are not shown: Solari traces the
occlusion and no screen-space technique runs. Shadow quality and Contact
shadows are not shown either: Solari traces the sun's shadows. Choosing a
denoiser sets ReSTIR to what that denoiser was measured best with
(`docs/solari-denoising.md`); the ReSTIR row changes it from there. While DLSS
RR or the MetalFX Denoiser runs there is no Anti-aliasing row, because both
anti-alias and upscale themselves. The Upscaler quality row is then the denoiser's
quality, and Native AA is full resolution.

A line appears under the Anti-aliasing or Lighting row only when there is
something to report. It gives the vendor runtime's version (XeSS, FSR 4), or why the
value that was asked for is not running (see Solari below).

**Shadows and detail.** Until 2026-12-07 one **Scene detail** row (Full or
Reduced) changed six things at once. Each now has its own row, with a line
under it that says what it does:

| Row | Values | What it changes |
| --- | --- | --- |
| Shadow quality | High, Low | High: a 2048 sun shadow map in 3 cascades to 100 m. Low: 1024 in 2 cascades to 60 m |
| Contact shadows | Off, Sun, Sun and lamps | Bevy's screen-space shadows, marched through the depth buffer toward the light. **Off by default** |
| Lamp light range | Full, Half | How far each lamp's point light reaches |
| Cloud quality | High, Low | Ray steps through the clouds: 28 view and 4 light steps, or 16 and 3 |

The starting values follow the GPU's class: High and Full on a discrete GPU,
Low and Half on an integrated GPU (`BRT_PROFILE=full|igpu` picks the
class). Contact shadows start off on both. Any `BRT_*` variable you set
still wins over these values.

Contact shadows are off by default because they darken the same crevices,
contacts and leaves that ambient occlusion darkens: with an AO technique on,
those places were darkened twice. Measured on a street view of a large dense
test scene (since removed), 4K, RTX 4090, CORTAO, scene pixels only: the sun's contact shadows made 1.6% of the pixels more than 20
levels darker. They also drew a hard line along the step's edge. Full detail had them
on until 2026-12-07. With **Contact shadows: Sun** the picture is the old Full
one again (0.007% of pixels more than 20 levels off).

**VSync and the FPS limit** (validated with PresentMon, RTX 4090, 120 Hz
panel): vsync on presents at 120.0 frames a second, every frame 8.33 ms apart.
A 90 limit with vsync on gives 90.0. A 60 limit with vsync off gives 60.0, frames 16.3 to
17.1 ms apart. The limiter waits out each frame's share of a second on the main
thread, sleeping and then spinning the last 1.5 ms. A benchmark runs without
vsync and without the limit, and puts both back after.

### Applying settings

Every setting is made without being asked for: there is no Apply button and
no "keep these settings?" question. Changes that rebuild GPU resources are
**gathered** for a moment and made together: each press starts a wait of
0.4 s again, and once the presses stop every gathered change is made in one
frame. Before 2026-12-10 each press made its change at once. A player
browsing the menu flipped an upscaler, its quality, Solari, its denoiser and
frame generation in quick succession, each rebuilding GPU resources. One such
session hung the GPU (a driver TDR) and lost the desktop. Gathering the
presses keeps that to one rebuild.

| Rows | How they change | Why |
| --- | --- | --- |
| Anti-aliasing, Upscaler quality, Frame generation | Gathered | The upscaler's SDK context (DLSS, XeSS, FSR: hundreds of MB at 4K), the render size and every target at it, optical flow and the presenter's frames |
| Ambient occlusion, AO resolution (CACAO, HBAO, CORTAO) | Gathered | The technique's targets and pipelines; the resolution is the targets' size |
| Lighting, Denoiser, ReSTIR | Gathered | Solari's scene and working set (1 to 2 GB), the denoiser's targets, ReSTIR's reservoirs |
| Reflection resolution (slider) | Gathered | Reallocates a pack probe's cubemap (up to 200 MB with its filtered copy) |
| Window, VSync | Gathered | The output size and the swapchain; a new present mode makes the swapchain again |
| AO quality rows | At once | Sample counts in a uniform: nothing is reallocated |
| Sun shadows, Shadow quality, Contact shadows | At once | Bevy resizes a shadow map of at most 48 MB in place; the rest are flags |
| Lamp light range, Lamp shadows, Cloud quality, Translucency, Lamps, Weather, Scatter detail, Clouds, Cloud shade, Depth of field, Motion blur, Haze, Vignette, Warm grade, Day cycle, Auto exposure, Water: Reflections and Shore, the camera rows, FPS limit | At once | Uniforms, lights and flags; the FPS limit is the CPU waiting. Water's Reflections draws the scene a second time; its Shore reads the ground under the sheet on the CPU, on the frame it is switched on |
| Water: Swell, Swell length (sliders) | Once the slider is still for a third of a second | They make the sheet's mesh again, and a sheet with a shore reads its ground again |
| Debug: overlays, Bloom, Glass transmission, Street reflections, CORTAO buffer | At once | Small targets at the render size; street reflections keeps its cubemap and only stops the probes reading it |
| Every other slider | At once | Uniforms |

The keys `U`, `Y`, `F`, `L` and `O` are gathered the same way. `Alt+Enter`
switches the window at once, on the main menu as in a scene.

- While a change waits its row shows both values in orange:
  `TAA -> FSR 3.1`. The arrows, and a key pressed again, step on from it.
- The GPU memory gate prices the **whole gathered set at once**
  (`GpuMemoryGate::price`), the same walk it makes the frame after. Solari
  and frame generation that each fit alone but not together are refused, and
  a window going fullscreen first takes what the view grows by. Where the set
  does not fit, none of it is made, the rows go back to what runs, and a line
  at the foot of the screen says why for six seconds ("Not changed: it does
  not fit in GPU memory. Solari: needs about 1.6 GB of GPU memory; 0.4 GB
  free").
- The set is made in a safe order. First comes what switches something off
  or makes it smaller (frame generation before its upscaler, the denoiser
  before Solari, a window going back to windowed). Then comes what switches
  on (Solari before its denoiser, the upscaler before its quality and frame
  generation), then a window going fullscreen, then vsync.

Capture plans and benchmarks set what they need directly on the camera and
the resources: none of this is in their way, and their changes are made at
once. `BRT_MENU_FUZZ` (below) presses the rows as a player does, gathered.

**Nothing is kept from one run to the next.** There is no settings file and
no memory of the last session. Every run starts from the defaults, and from
what the command line and the `BRT_*` variables say. The launcher does not
remember a GPU or an API either; it asks every time.

**Each demo starts its camera from the defaults.** A demo makes a new camera,
and the camera's settings are its own: anti-aliasing and the upscaler, its
quality, frame generation, ambient occlusion and its rows and sliders,
lighting, the denoiser, ReSTIR, bloom, and the lens rows, which follow each
scene's own look. The window, vsync, the FPS limit, the shadow and detail
rows and the reflection resolution are not the camera's, and stay as set
until the demo is closed.

Both rules are there for measurement. A benchmark, a capture plan and a
comparison between two machines start from a state that is known, and two
runs of the same demo can be set side by side. They are the demo's rules,
not the crates'. `bevy_render_targets` keeps no settings and writes nothing
to disk: a camera runs what its `RenderFeatures` say, and a game that keeps
its player's choices through every level and from one session to the next
gives each new camera those choices. The README's "Add it to your app"
shows how.

The **performance overlay (top left)** shows smoothed FPS, frame time in milliseconds, and an 88-frame
frame-time graph: green at 60 FPS or better, yellow down to 30 FPS, red below
30 FPS. Under the graph it names the graphics API and the GPU the demo runs on
(`API Vulkan   GPU AMD Radeon RX 6850M XT`). `H` hides the menu bar; `F1`
hides the overlay independently. The keyboard shortcuts still work when the
bar is hidden.

### HBAO

The Ambient occlusion row lists Off, VBAO, CACAO, HBAO and CORTAO. HBAO (since
2026-12-06) is horizon-based ambient occlusion, the algorithm Bavoil, Sainz
and Dimitrov published in 2008, written in WGSL here
(`crates/bevy_render_targets/src/hbao.rs`; it is not NVIDIA HBAO+). Around
each pixel it marches the depth buffer in several screen directions and finds how
high the geometry within the radius rises above the surface. It takes the
part of the hemisphere below that horizon out of the ambient light. The
directions are rotated and the steps offset in a 4x4 pattern, which a
depth-aware blur in two passes removes. It reads the depth prepass only: the
surface normal is rebuilt from depth, so a normal map adds no occlusion to a
flat surface. Its rows in the Graphics menu:

| Row | Values |
| --- | --- |
| **AO quality** | Low (4 directions of 4 steps), Medium (6 of 4), High (8 of 4, the setting of the public reference sample; the default), Ultra (8 of 8) |
| **AO resolution** | Half (the default: one pixel in four is computed and the result is upsampled along depth), Full |
| **HBAO radius** | 0.1 to 3 m, 0.75 by default, the radius CACAO and CORTAO have here. Close to the camera it is limited to a quarter of the picture's height |
| **HBAO intensity** | 0 to 4: an exponent on the result. 1 is the occlusion as computed; the default is 1.5, the reference sample's |

On the RX 6850M XT (Vulkan, 1600x900, one view of a large dense test scene
since removed, 2026-12-06) it takes
0.46 ms of GPU time at half resolution and 0.88 ms at full. CACAO (half
resolution) takes 0.68 ms and CORTAO (half resolution) 0.38 ms in the
same runs. Its occlusion is softer than the others'. It spreads further from a
ledge or a kerb than ray-traced occlusion does, and at half resolution the
blur that removes the sampling pattern is about 14 pixels wide. Against the
ray-traced reference in that view it is right on walls and kerbs and 12% too
light on the hedge (README, "Measured against ray-traced occlusion"). The
benchmark has been run with it on the RX 6850M XT (DX12), the RTX 3050 Ti and
the Iris Xe (Vulkan), and a still view on the A18 Pro (Metal).

Patent note: NVIDIA holds US 8,878,849 B2, 'Horizon split ambient occlusion'
(filed 2007, granted 2014, listed as active). Whether it covers this
algorithm is a legal question that has not been looked at; it is left as
an open decision.

## Camera modes and static cameras

`CameraMode` has three states:

- **Static**: the camera is a fixed placement; free movement is disabled.
- **Walk**: grounded movement on a flat floor at `y = 0` plus a 2.2 m eye
  height. Q/E vertical input is ignored; horizontal WASD movement is kept.
- **Fly**: the normal 6-DOF free camera. Every scene opens in Fly.

The 1/2/3 keys and the **Static camera** row select a fixed view and stop
free movement. `Alt+F` leaves that and cycles Walk -> Fly -> Walk; from Static
the first press enters Walk. `Esc` opens the Esc menu and releases the mouse; Resume (or `Esc` again) returns to the mode you were in.
Selecting a static camera again locks movement.

The static cameras are the shown pack's `[[camera]]` entries, in the
manifest's order ([`packs.md`](packs.md)); `BRT_CAMERA=n` starts on camera
`n`. The General menu's **Camera mode** row also selects Static, Walk or Fly. Walk mode is intentionally simple: it
has floor clamping but no wall, step, or prop collision yet.

## Ray-traced AO reference

`BRT_AO_REFERENCE=1` with CORTAO selected (the default) replaces the ambient occlusion
in the picture with one traced against the scene's triangles. It traces four
cosine-weighted rays per pixel and frame, as long as CORTAO's radius, and averages them
while the camera stands still. The average starts 90 frames after the last
mesh joined the scene, and starts again when the camera, the radius or the
scene changes. Cut-out materials are tested against their alpha, so a hedge
is leaves and not solid cards. The occlusion goes where CORTAO's would, so the
rest of the picture is lit exactly as with any AO technique. A screenshot
of it is what the techniques' screenshots are compared with.

It uses the acceleration structure Solari builds
(`SolariSceneRules::keep_without_camera`), so it runs where Solari can: Vulkan
or Metal with ray queries. It is a measuring tool (about 30 FPS on the RX
6850M XT at 1600x900) and is not in the menus. The measurements made
with it are in the README ("Measured against ray-traced occlusion").

CORTAO's own settings in the demo follow from those measurements: slope
compensation 2 (the reference's 4 is 7 to 12% too dark on hedges), and full
resolution, as in the reference. Half resolution measured the same average
brightness under TAA for 40% of the time, but it rebuilds the buffer from 2x2
blocks. The blotches are too large for a temporal filter to average away.
Under an upscaler it traces a third of the output resolution, so the
occlusion read as noise. It stays available in the menus and as
`BRT_CORTAO_HALF=1`. CACAO runs at full resolution in the demo for the
same reason (`BRT_CACAO_HALF=1` for half). Measured still at 4K under TAA
on a street view of a large dense test scene since removed (RTX 4090,
2026-12-07), the mean temporal deviation on a shop window and a wall box
beside it was 0.14 for CORTAO at
full resolution against 0.40 to 0.48 at half. For CACAO it was 0.26 to 0.40 at
full resolution against 0.39 to 0.54 at half (0-255 luminance; 0.05 with no
AO). The demo advances CORTAO's `random_seed` once per
rendered frame (`FrameCount`). It used the clock (`elapsed × 60`) before
2026-12-07, which at 120 FPS changed the noise every second frame and made
AO-darkened surfaces shake under TAA and every upscaler.

## Sky, day/night, and moon

The demo uses Bevy 0.20's built-in `Atmosphere` (physical sky, sun disk, and
atmosphere-driven IBL), not the old `bevy_atmosphere` example crate. It is on
by default; `BRT_NO_ATMOSPHERE=1` falls back to the static San Giuseppe
environment map.

The sky has one sun, placed either by hand (the sun sliders) or by a clock.
The clock moves it along an arc: it rises at the arc's heading, stands
highest at noon, 90 degrees round, and sets opposite where it rose. Each
scene has an arc of its own, put through the sun its manifest gives when the
scene opens: the default arc (heading 0, noon at 75 degrees) turned, and
raised if the scene's sun stands higher than 75 degrees. A sun at one height
is on an arc twice a day, rising and setting; the scene's arc is the one of
the two whose heading is nearer 0, so a sun in the west is an evening sun.
A sun at azimuth -43.6, elevation 55 is a morning sun at about 9:00 on an
arc of heading -90; the Beach House's (-137, 3.7) is setting, at about 17:50
on an arc of heading 46.

- **Go to night / Go to day** (`N`, or the Scene menu's button) moves the sky 12
  hours on over 4 seconds. From a hand-placed sun the clock starts where that
  sun is, so nothing jumps, and it stops again afterwards. A second press
  comes back to the same sun and the same exposure.
- **Day cycle** (a row in the Scene menu) runs the clock: a 240-second day
  (`BRT_DAY_SPEED` sets hours per second, 0 holds the clock). It also
  starts from the current sun.
- **Time of day** (a slider) holds the clock at that hour on the scene's
  arc. The sun's strength, the exposure and the lamps follow, as at that
  hour of the day cycle; the clock does not run on.
- **Sun orbit** swings the sun round the scene, about the vertical through
  its origin, at the height the time of day gives it: east to west, north to
  south, or all the way round a house at one hour. 0 is the scene's own sun;
  the clock goes on along the turned arc, and a new scene, the tour and the
  benchmark start at 0. **Noon elevation** sets the arc's height at noon.
  Neither starts or stops the clock: with the clock off they move the
  hand-placed sun.
- Dragging the sun azimuth, sun elevation, sun intensity or exposure sliders
  hands the sky back to the sliders. The arc is put through a sun placed by
  hand (keeping its noon height unless the sun is higher, and the one of
  its two hours whose heading is nearer the arc's), so Time of day and Sun
  orbit go on from it; the orbit stays as it was.
- Every sun slider and the exposure slider shows what runs, whoever set it:
  the clock, a scene change, the dev API (`demo.sun`) or a capture plan.

The tour, the benchmark and a capture plan's `time_hours` hold the clock on
the default arc, whatever the scene's sun, so that an hour is the same sky in
every run.

Under the clock the sun is the same light as on a hand-placed sky. Bevy's
atmosphere already reddens and dims the sun near the horizon, for the sky and
for everything it lights, so the demo does neither. (Until 2026-12-06 the
cycle tinted and dimmed the sun a second time, which turned sunsets and the
scene under them a muddy orange-brown.) The demo only fades the sun out below
the horizon, moves the exposure and switches the lamps on at
dusk. The exposure is EV100 13.5 by day and 6.0 at night, so the lamps
light the street instead of being washed out. The moon is always the second light, opposite the sun; the two
crossfade through twilight instead of switching at a threshold.

The lamps follow the sun's height on a hand-placed sky too: they are off by
day and come on as the sun goes down. Until 2026-12-06 a hand-placed sun
left them on at any hour; `BRT_LAMPS_BY_DAY=1` is that behaviour. With a
hand-placed sun the exposure is whatever the slider says, which is the main
difference left between the two modes. A moving sun also makes every shadow crawl; that comes with a
four-minute day.

A scene file can have emissive lamp glass and no punctual lights. For a pack
file marked `lamps = true` ([`packs.md`](packs.md)) the demo searches the
materials by name for lamp glass, bulbs and lanterns and adds a real point
light at each. Overlapping emissive pieces are collapsed into one light per
physical fixture. Lamp-glass materials are also forced into HDR emissive, so
with bloom the fixtures visibly glow instead of just showing a flat surface.
That is what makes the lamps light the scene at night, while the moon stays
dim (30 lux) so it does not wash the practical light out.

### Clouds

Volumetric clouds are part of the demo (`crates/demo/src/clouds.rs`
and `clouds.wesl`), on by default:

- A dome around the camera is drawn in the transparent pass; its fragment
  shader marches a cloud layer between 1.5 and 3.7 km and blends the result
  over Bevy's atmosphere. The sky, the sun disc and the moon stay Bevy's, and
  only sky pixels are shaded, because everything else is in front of the dome.
- The shapes come from a 64x64x64 tileable noise texture (Perlin-Worley shape,
  Worley detail, two Perlin fields for where the clouds are and how high they
  reach). It is generated on the CPU at startup, in a background task; the clouds
  appear a moment after the scene.
- They are lit by the scene's sun and moon. The demo reddens and dims each
  light by the air between it and the cloud layer. So clouds turn pink at
  sunset, stay lit a little after the ground has lost the sun, and are moonlit
  at night. They follow the day cycle and the day/night swap with no state of
  their own, and the sun and moon cross over without a pop.
- The wind carries them at about 60 km/h.
- **Cloud cover** (a slider in the Scene menu) goes from a clear sky (0) to overcast
  (1); the default is 0.45.
- The view ray takes 28 steps (16 on the iGPU profile), each with 4 (3) more
  toward each light. The start of each ray is offset per pixel; with TAA or a
  temporal upscaler the offset changes every frame and is averaged away,
  otherwise it stays fixed.

Cost, at 1920x1200 without an upscaler: about 1% of the frame rate in the
street (little sky in view) on every GPU measured. With the sky filling most
of the picture it costs 1.5 ms on the RX 6850M XT and 3.5 ms on the Iris Xe
(measured on a large dense test scene, since removed).

By default the clouds are sky and nothing else: they do not change any light
in the scene. The drifting layer would make every lighting and AO comparison
depend on where the clouds happen to be, so the scene's light is held
constant. The dome is drawn on a render layer of its own, which the player's
view draws and a pack probe's cubemap camera does not.

**Cloud shade** (the Scene menu's row under **Clouds**, `BRT_CLOUD_SHADE=1`) is
the opt-in demonstration of clouds shading the scene, off by default like Solari. With
it on, what the cloud layer lets through from the sun to the scene is worked
out on the CPU every frame, from the same noise the clouds are drawn from.
It dims the sun's light: to a quarter under a thick cloud, which stands for
the light a cloud scatters down. A pack probe's cubemap is retaken with the
clouds in it. It is one number for the whole scene, not a shadow with an edge
that crosses it: a scene is a few hundred metres across at most and a cloud
is kilometres. At the default cover of 0.45 the sun
is out about two thirds of the time.

Limits with cloud shade on: under a cloud the shadows get fainter, not
softer. The light a cloud takes from the sun is not given to the sky light.
The clouds are not in the sky light or in the sky map's reflections,
which come from Bevy's atmosphere (a pack probe's cubemap has them).

### Solari (raytraced lighting)

`L`, or the Graphics menu's **Lighting** row, switches the camera between the
rasterised lighting (shadow maps, the lamps as point lights, sky light from
the atmosphere) and **Solari**, Bevy 0.20's raytraced direct and indirect
lighting (`bevy_solari`). `BRT_LIGHTING=solari` starts with it. The
switch is `RenderFeatures::lighting` in `bevy_render_targets`
(`crates/bevy_render_targets/src/solari.rs`), next to the AO and upscaler
selections; the demo only adds what is said about the lamps below.

Under Solari:

- Opaque surfaces are drawn deferred and lit by rays: the sun and the moon
  with traced shadows, the sky, light bounced off the scene, and every
  surface that emits light.
- **The lamps light the scene through their glass.** Solari has no point or
  spot lights (Bevy 0.20), and it reads a material's emission as radiance
  that the camera's exposure applies to. So while Solari is on the demo
  multiplies the emission of the lamp glass and bulbs by 2000 (tens of
  thousands of nits, about what the point lights give). It multiplies the
  emission of shop signs by 150. The point lights stay, and still light glass
  and other blended surfaces, which are drawn forward.
- The sun's shadow maps are not drawn, and the selected AO technique is kept
  but its pass is not run: Solari traces both.
- Rays treat every surface as opaque. Glass and transmissive surfaces are
  therefore not in the raytraced scene (light passes through them).
  Neither are cut-out surfaces such as leaves: a leaf card would block
  rays as its whole quad and a tree would be a solid, black blob. Trees and
  hedges cast no shadow under Solari and are not shadowed.
  (`SolariSceneRules::masked_block_rays` puts them in.)
- Leaves and curtains do not let light through (the Translucency row has
  no effect). A translucent surface is drawn forward, where the sun and the
  lamps light it without shadows. Next to ray-lit walls the hedges
  glowed in the shade and at dusk.
- ReSTIR (reuse of light samples between pixels and frames) is on without
  a denoiser and off with one. With a denoiser it costs half the frame rate and adds
  nothing to the picture, still or moving (`docs/solari-denoising.md`).
  `BRT_SOLARI_RESTIR=0|1` sets it.
- A denoiser takes the grain out: **SVGF** (this workspace's own filter,
  wherever Solari runs), **DLSS RR** (NVIDIA) or the **MetalFX Denoiser**
  (Apple, macOS 26 or later). The last two also upscale. The Graphics menu's
  Denoiser row lists those this GPU runs; `BRT_SOLARI_DENOISER=svgf`,
  `dlss-rr` or `metalfx-denoiser` starts with one.

Where it runs: Solari needs ray queries and arrays of buffers and textures in
shaders.

| GPU | API | Solari |
| --- | --- | --- |
| RX 6850M XT | Vulkan | Runs |
| RX 6850M XT | DX12 | No: wgpu's DX12 backend has no arrays of buffers |
| RTX 3050 Ti | Vulkan | Runs |
| RTX 3050 Ti | DX12 | Not run; the same wgpu limit applies |
| Iris Xe | Vulkan, DX12 | No: no ray queries |
| Apple A18 Pro | Metal | Runs: about 1.6 FPS fullscreen, 15+ FPS in a small window (640x360 to 720x406) with a denoiser (SVGF or the MetalFX denoiser, about 19-20 FPS) |

On the A18 Pro it runs with a defect that is open: only the sun lights the
scene. The lamps glow and light nothing, and a street in the shade is nearly
black, by day and at night, with every denoiser and without one. The same
build on Vulkan has lamp light and bounced light. It is in every picture
taken on the Mac since Solari first ran there (2026-12-06), and was missed
because the first view judged was a sunlit one. Auto exposure, translucency,
the clouds, glass, the probes, the scene profile and the upscaler were each
switched off in turn without effect. What is left is in `bevy_solari` or wgpu's Metal backend and has not
been looked into.

Where it cannot run the Graphics menu has no Lighting row. With a selection made
with `BRT_LIGHTING` the picture is rasterised, and a line in the Graphics menu
gives the reason ("Solari not running: this GPU or graphics API lacks
arrays of buffers; wgpu has them on Vulkan").

Cost and quality: without a denoiser it is a demonstration, not a way to
play. The player's benchmark then runs at 10 FPS on the RX 6850M XT (96
rasterised), at 21 FPS on the RTX 3050 Ti (58 rasterised) and at 3 FPS on
the A18 Pro (23 rasterised). The picture is grainy: TAA averages some
of the grain, and an upscaler makes it faster and visibly noisier, because
each traced pixel then covers four. With a denoiser and an upscaler the
picture is clean. The benchmark then runs at about 40 FPS on both discrete
GPUs (SVGF with FSR 3.1 Quality on the RX 6850M XT, DLSS RR Performance on
the RTX 3050 Ti). On the A18 Pro it runs at 12 FPS (MetalFX Denoiser or SVGF, at
MetalFX Performance). These numbers were measured on a large dense test scene
(since removed); more are in `docs/solari-denoising.md`.

Optional scripted-startup overrides (the menus are the normal
interface):

| Variable | Effect |
| --- | --- |
| `BRT_CAMERA=n` | Open on the shown pack's static camera `n` (its `[[camera]]` entries, counted from 0) |
| `BRT_AO=vbao` / `cacao` / `hbao` / `off` / `cortao` | Override the starting AO technique (CORTAO; `gtao` is the legacy VBAO alias) |
| `BRT_UPSCALER=fsr1` / `fsr` / `fsr4` / `dlss` / `xess` / `metalfx` | Start with an upscaler enabled (`fsr` is FSR 3.1; `fsr1` is the cheap spatial FSR 1 with a small TAA in front; `metalfx` is Apple's temporal scaler, Metal only) |
| `BRT_QUALITY=native` / `balanced` / `performance` / `ultra` | Starting upscaler quality |
| `BRT_FRAMEGEN=1` | Start with frame generation enabled |
| `BRT_FRAMEGEN_DEBUG=only-generated` / `internals` | Show only generated frames (their artefacts become visible), or FSR's internals |
| `BRT_FRAMEGEN_PROTECT_UI=0` | Let frame generation move the UI with the picture (on by default), to see what UI protection does |
| `BRT_SUN=lux` | Override the directional-light illuminance |
| `BRT_DAY_NIGHT=1` | Start the sun/moon cycle immediately |
| `BRT_TIME_HOURS=22` | Start the cycle at a given hour (0 to 24) |
| `BRT_DAY_SPEED=x` | Hours per second while the day cycle runs (default 0.1: a 240-second day); `0` holds the clock |
| `BRT_NIGHT=1` | Start with the day/night swap: the sky goes to night as the demo starts |
| `BRT_CLOUDS=0` | Start without the clouds |
| `BRT_CLOUD_COVER=x` | Cloud cover, 0 (clear) to 1 (overcast); default 0.45 |
| `BRT_CLOUD_SHADE=1` | A cloud in front of the sun dims it, and a pack probe's cubemap has the clouds (off by default; the menu's **Cloud shade** row does the same) |
| `BRT_CLOUD_STEPS=n` | Steps along each view ray through the clouds (default 28 at Cloud quality High, 16 at Low) |
| `BRT_LIGHTING=solari` | Start with Solari, the raytraced lighting (see Solari above) |
| `BRT_SOLARI_RESTIR=0` | Solari without ReSTIR: faster, far noisier without a denoiser (`1` turns it on where a denoiser's default is off) |
| `BRT_SOLARI_DENOISER=svgf` | Start Solari with a denoiser: `svgf`, `dlss-rr`, `metalfx-denoiser` (default `none`) |
| `BRT_PRESENT=vsync` | Fix how frames are presented: `vsync` (strict: a late frame waits for the next refresh), `relaxed` (a late frame is shown at once and tears), `immediate` (no vsync) or `mailbox`. Unset, the demo presents with strict vsync and a benchmark without. The Display menu's **VSync** row switches vsync on and off live; with it on, the mode is the one this variable picks. Until 2026-12-07 the default was Bevy's `AutoVsync`, which is `relaxed` where the driver offers it. On Vulkan a late frame went through, and every frame over 8.3 ms on a 120 Hz panel tore (RTX 4090, 4K, about 5% of frames on the tour) |
| `BRT_CORTAO_RADIUS`, `_SCREEN_RADIUS`, `_SLOPE`, `_BACKFACE_THRESHOLD`, `_BACKFACE_BOOST`, `_MIP_BIAS`, `_STRENGTH` | Set one of CORTAO's parameters at start (tuning runs) |
| `BRT_CORTAO_VIEW=ao` | Show CORTAO's occlusion buffer instead of the picture (`bent`: its bent normals) |
| `BRT_CORTAO_HALF=1` | CORTAO traces one pixel in four (the demo traces every pixel, as the reference does; the menu's **AO resolution** row does the same) |
| `BRT_CACAO_HALF=1` | CACAO runs at half resolution (the demo runs it at full resolution; the library's default is half; the menu's **AO resolution** row does the same) |
| `BRT_AO_REFERENCE=1` | Measuring tool: the ambient occlusion is ray-traced against the scene (needs ray queries and CORTAO as the AO technique; see "Ray-traced AO reference") |
| `BEVY_RENDER_TARGETS_LOCK=dlss,solari` | Render targets not to offer (read by `bevy_render_targets`, not by the demo; `--lock` does the same) |
| `BRT_AMBIENT=n` | Override `GlobalAmbientLight` brightness |
| `BRT_IBL_INTENSITY=n` | Override environment-light intensity |
| `BRT_NO_ATMOSPHERE=1` | Use the static environment map instead of the built-in atmosphere |
| `BRT_NO_IBL=1` | Disable the environment-map / atmosphere IBL |
| `BRT_NO_SUN=1` | Disable the sun and moon lights |
| `BRT_SKYBOX=1` | Static-env fallback: render the environment cubemap as a skybox |
| `BRT_FULLSCREEN=1` | Borderless fullscreen on the primary monitor |
| `BRT_NO_BLOOM=1` | Disable bloom |
| `BRT_BLOOM=x` | Bloom intensity (default 0.04) |
| `BRT_AUTO_EXPOSURE=0` | Start with the fixed exposure (the menu's **Auto exposure** row does the same) |
| `BRT_AUTO_EXPOSURE_FLOOR=x` | What auto exposure brings a dark picture to, in stops below white (default -3.4) |
| `BRT_TRANSMISSION_STEPS=n` | Copies of the picture taken for what is seen through glass (default 1; 0 makes glass black) |
| `BRT_STREET_PROBE=0` | No cubemap from a pack's `[probe]`: the scene reflects the sky's environment map and is lit by it |
| `BRT_REFLECTION_RES=n` | Sharpness of a pack probe's reflections, 25 to 100 percent (default 100). At 100 a cubemap face is as many pixels across as the view is high, to the nearest power of two (2048 at 2160 lines, 1024 at 1080), at most 2048. The menu's **Reflection resolution** slider does the same |
| `BRT_LAMPS_BY_DAY=1` | The lamps stay on by day |
| `BRT_CONTACT_SHADOWS=n` | Contact shadows: 0 none (the default since 2026-12-07, on every GPU), 1 the sun's (the discrete-GPU default until then), 2 the lamps' too (about a third of the frame rate on the RX 6850M XT). The Graphics menu's **Contact shadows** row does the same; with 0 the camera has no contact shadows at all and the row has no effect. Under an upscaler too. Bevy 0.20 marched them over the whole depth buffer while the view is drawn into a corner of it. From 2026-12-07 until the march was corrected (`patches/README.md`, "`bevy_pbr` 0.20.1") they were off under an upscaler |
| `BRT_NO_TRANSMISSION=1` | Translucency does not start on, whatever `BRT_TRANSLUCENCY` says |
| `BRT_TRANSLUCENCY=1` | Leaves, plants and curtains let light through (off by default; the menu's **Translucency** row does the same) |
| `BRT_NO_PRACTICAL_LIGHTS=1` | Skip the point lights the demo places at a scene's lamps |
| `BRT_LIGHT_RANGE_SCALE=x` | Scale every practical light's range (clustered-light cost) |
| `BRT_SUN_SHADOWS=0` | Sun/moon without shadow maps |
| `BRT_SHADOW_FILTER=hw2x2` / `temporal` | Shadow filtering method (default Gaussian) |
| `BRT_CASCADES=n`, `BRT_SHADOW_DISTANCE=m` | Cascade count and maximum shadow distance |
| `BRT_SHADOW_MAP_SIZE=n` | Directional shadow-map resolution (default 2048 at Shadow quality High, 1024 at Low) |
| `BRT_ANISOTROPY=n` | Anisotropic filtering for all textures: 16 by default since 2026-12-14 (ground and walls seen at a low angle were two or three mip levels coarser without it); `1` is plain trilinear, the glTF filters, as before. Images without a sampler of their own (the reflection maps filtered from a pack probe's cubemap) are trilinear either way. Before 2026-12-07 the demo made them nearest, which gave the blocks in reflections on window glass hard edges |
| `BRT_PROFILE=full` / `igpu` | The GPU class the Graphics menu's shadow, lamp and cloud values start from; `igpu` is picked automatically on integrated GPUs (see below) |
| `BRT_FPS_LIMIT=n` | Start with an FPS limit of `n` (the Display menu's **FPS limit** row does the same; lifted during a benchmark) |
| `BRT_MENU=graphics` | Open a menu at the start (`general`, `scene`, `graphics`, `display`, `debug`), for screenshots |
| `BRT_DEBUG=1` | The main menu lists the test grounds (the Proving Ground), as `--debug` does |
| `BRT_SCENE=<pack id>` | Open on that pack, as `--scene` does |
| `BRT_PACKS=<folder>` | Look for installed packs in that folder instead of `packs/` beside `assets/` (see [`packs.md`](packs.md)) |
| `BRT_DIRECT_DRAWING=0` / `1` | Draw meshes directly instead of with indirect, GPU-culled draws. On by default on Intel GPUs with DX12 only (see below) |
| `BRT_OCCLUSION_CULLING=1` | Bevy two-phase GPU occlusion culling for the camera and sun cascades (no gain measured on Iris Xe) |
| `BRT_PRESENT=immediate` / `mailbox` / `relaxed` | Present mode (default strict vsync; see above) |
| `BRT_PLAN=plan.toml` | Run a capture plan in this launch: set cameras, upscalers, qualities, AO, lighting and denoisers live, let each settle, measure frames, save a screenshot and a JSON line per capture, exit. `BRT_PLAN_OUT=file.jsonl` moves the output (default next to the plan). See [`capture-plan.md`](capture-plan.md) |
| `BRT_DEV_API=1` / `<port>` | Development: drive this one running demo from outside (set settings, read what runs, settle, screenshot, measure) over the Bevy Remote Protocol on 127.0.0.1 (`1` is port 15702), without relaunching it per test. Needs a build with `--features dev-api`; `scripts/dev-api.py` is the client. See [`dev-api.md`](dev-api.md) |
| `BRT_DETERMINISTIC=1` | Determinism mode, for screenshots that compare between runs and machines: day clock and tour stopped, clouds frozen, auto exposure off unless `BRT_AUTO_EXPOSURE=1`, camera static. A plan's `deterministic = true` does the same (see [`capture-plan.md`](capture-plan.md)) |
| `BRT_MENU_FUZZ=<frames>[,<seed>][,<Row>\|<Row>...][,immediate]` | Development aid: presses a random arrow of the menu bar every `<frames>` frames once the scene is ready (as a click does), and logs each press. Rows named as logged (`Upscaler\|Lighting`) limit it to those. By default it uses the menu as a player does: heavy presses are gathered and made once they stop. `immediate` makes every change at once, without the wait, to stress the renderer with one rebuild per press (e.g. `BRT_MENU_FUZZ=30,1,Upscaler\|UpscalerQuality,immediate`) |
| `BRT_CAMERA_POS=x,y,z` + `BRT_CAMERA_LOOK_AT=x,y,z` | Place the start camera exactly (scripted captures). The Debug menu's **Position readout** shows both for the current view (`POS`, `LOOK`), with its yaw and pitch and the sun's azimuth and elevation (`BRT_SUN_AZIMUTH`, `BRT_SUN_ELEVATION`). A screenshot with the readout is then enough to stand in the same place under the same sun |

### The player's benchmark

`--scene <pack id> --benchmark`, the main menu's Benchmark button with a
pack chosen, or Esc > Run benchmark. `--benchmark` without `--scene`, which
is what the launcher's Benchmark button passes, measures the Proving Ground.

- Measures 20 s from where the scene is looked at, the view swaying about
  its spot, after a 5 s warm-up, with the settings as they are. It is never
  the camera tour: the tour's flights go straight from one camera to the
  next, through whatever is between them. A line at the top counts down;
  Esc cancels. The menu bar is hidden while it runs.
- `--benchmark` (and the launcher's button) starts from the defaults and the
  `BRT_*` variables, as every run does.
  Esc > Run benchmark measures what is applied at the time.
- Vsync is off while it runs and comes back after (the JSON line's
  `present` field says what was used). With vsync the number depends on the
  display: a late frame waits for the next refresh. Before 2026-12-07 the
  demo's vsync let a late frame through on Vulkan and held it on DX12,
  which cost the RX 6850M XT 17% of its average on a 120 Hz panel.
  `BRT_PRESENT` fixes the mode instead.
- It does not exit. The Esc menu opens with the result: average and 1% low
  frame rate (the slowest 1% of frames), frames and seconds, the frame rate
  shown when frame generation is on, GPU and API, window size, AO, upscaler.
- The same JSON line as the scripted bench (with `"started_by":"player"`) is
  appended to `benchmark.jsonl` in the screenshot folder (see F12 below),
  with a screenshot `benchmark-<time>.png` beside it.

### Scripted benchmark mode

Used by `scripts/bench.ps1` / `bench_matrix.ps1`:

| Variable | Effect |
| --- | --- |
| `BRT_BENCH_SECONDS=n` | Measure `n` seconds once the scene is ready to render (see "Loading screen") and the warm-up is over, write one JSON line, exit. A scene not ready within `BRT_READY_TIMEOUT` exits 3 with what was pending, and writes no line |
| `BRT_BENCH_WARMUP=n` | Warm-up seconds before measuring, counted from the handoff (default 12) |
| `BRT_READY_TIMEOUT=n` | Seconds the loading screen waits for the scene to be ready to render (default 120); see "Loading screen" |
| `BRT_BENCH_FRAMES=1` | Adds every measured frame time to the line (`frame_ms`), for stutter |
| `BRT_BENCH_OUT=path` | JSONL output (default `demo_bench.jsonl`) |
| `BRT_BENCH_LABEL=text` | Cell label copied into the line |
| `BRT_GPU_TIMINGS=1` | Add Bevy's per-pass GPU timestamps (`gpu_ms`) to the line. Not available on Apple GPUs (no timestamps inside passes) |
| `BRT_BENCH_SCREENSHOT=path` / `0` | Where the end-of-run screenshot goes (default `<label>.png` next to the output), or `0` for none |
| `BRT_BENCH_MOTION=pan` | Sway the camera ±8° around its spot (5 s period) while warming up and measuring, to see how motion vectors are used |
| `BRT_BENCH_MOTION=cut` / `cut-noreset` | After measuring, jump to the next static camera and take the screenshot 2 frames later, with or without resetting TAA/upscaler history |
| `BRT_BENCH_MOTION=tour` | Measure one loop of the camera tour through the shown pack's manifest cameras (below); `BRT_BENCH_SECONDS` is optional and ignored |
| `BRT_TOUR_SHOTS=n` | With `tour`: also save `n` screenshots evenly along the loop as `<label>-tour-NN.png` (they cost frames; leave off for timing) |

With frame generation on, the bench line also gets `framegen_rendered` and
`framegen_generated`: the frames rendered and generated while measuring.
In-engine screenshots show rendered frames. To see generated ones, use
`BRT_FRAMEGEN_DEBUG=only-generated` and capture the desktop
(`scripts/capture_screen.ps1`).

Camera tour (T in the demo, `BRT_TOUR=1` from the start, or the bench's
`tour` motion): a loop through the shown pack's static cameras (its
`[[camera]]` entries, in order), from the last back to the first. A scene
with fewer than two cameras in different places has no tour; the bench's
`tour` motion then measures `BRT_BENCH_SECONDS`, or 20 s, from where the
scene opens.

- At each camera the view holds 4 s and pans from the side it arrived on
  toward the side it leaves by. In flight it looks ahead along its path and
  turns to the next view as it slows down.
- The sky runs `BRT_TOUR_DAYS` full days a loop (default 3) from
  `BRT_TIME_HOURS` (default 10:00). The clock slows to a quarter around
  sunset and sunrise and runs fast through noon and midnight.
- The lamps are off by day. From about 10° of sun elevation the lamp glass
  and signs start to glow; around sunset the point lights come on one by
  one; at dawn the other way round. This staging applies whenever the
  day/night cycle runs, not only in the tour.

After measuring, the demo saves a screenshot of its own frame, read back from
the GPU. It needs no OS screen-capture permission, so it also works over SSH
and on machines nobody is watching. The line records the result:

- `screenshot`: the PNG's path (`null` if it was not written within 10 s).
- `os`, `kernel`, `cpu`, `cpu_cores`, `memory`: the machine.
- `adapter`, `backend`, `driver`, `driver_version`: the GPU.
- `output` and `viewport`: the window's and the camera's size in pixels.
- `demo_version`, `timestamp_unix`.

One line plus its PNG is a complete, self-describing result, for collecting
benchmarks from other machines.

`F12` saves a screenshot at any time, outside benchmark mode too. It goes to
`BRT_SCREENSHOT_DIR`, else `screenshots/` in the working directory
(`~/Pictures/brt-demo` when the game runs from a macOS application bundle), else
the temp directory. The log says where.

Each line also carries `cpu_phases`, the CPU-side frame breakdown:

- `main_ms`: one main-world update.
- `render_ms`: the render world's frame, made up of the parts below.
- `acquire_ms`: time blocked getting the swapchain image. A high value
  means the frame is GPU- or display-bound.
- `record_ms`: render-graph systems.
- `queue_submit_ms`: the graph's submissions.
- `present_ms`: the final submit and present.

To see what is inside a phase, build the demo with the `trace` feature into
its own target directory and run a cell with it. The trace adds wgpu-core and
wgpu-hal scopes to Bevy's own spans. It is written to `trace-*.json` in the
working directory when the demo exits; open it in https://ui.perfetto.dev.
Set `RUST_LOG` as shown: Bevy's default filter (`wgpu=error`) hides wgpu's
spans.

```powershell
cargo build -p demo --release --features full,trace --target-dir target/trace
powershell -ExecutionPolicy Bypass -File scripts\bench.ps1 -Adapter AMD -Backend dx12 -Seconds 3 -Warmup 6 -Exe target\trace\release\demo.exe -Env @{ RUST_LOG = "info,wgpu=info,wgpu_core=info,wgpu_hal=info" }
```

`gpu_total_ms` is the sum of the timed passes. CORTAO, CACAO, HBAO and FSR 3.1
have their own spans (`cortao`, `cacao`, `hbao`, `fsr3_upscale`). DLSS, FSR 4 and
XeSS run on their own command lists and are not timed.

## Loading screen

A scene starts behind an opaque loading screen (the project's name, a bar,
and each condition with how far it is). The screen hands off to the scene only when
it is ready to look right. The scene renders underneath all along: that is
what compiles its pipelines, draws its shadow maps and takes a pack probe's
cubemap. The readiness is `bevy_render_targets::RenderReadiness`
(`crates/bevy_render_targets/src/readiness.rs`), usable by any app; the
screen and the demo's own conditions are `crates/demo/src/loading.rs`.

| Condition | Met when | Bevy 0.20 API |
| --- | --- | --- |
| `assets` | The glTF files (and the environment maps without the atmosphere) and everything they depend on are loaded. A failed file is listed and not waited for | `AssetServer::get_recursive_dependency_load_state` on each `Handle<Gltf>` (its `#Scene0` does not list the textures) |
| `uploads` | Every texture, mesh and `StandardMaterial` extracted to the render world has its GPU version, including those Bevy deferred to later frames (upload budget, a material waiting for its textures) | `ExtractedAssets<A>` before and `RenderAssets<A>` / `ErasedRenderAssets` after `prepare_assets::<A>`, in the render world, reported to the main world |
| `pipelines` | No pipeline is queued or compiling. A pipeline that failed is counted, not waited for | `PipelineCache::waiting_pipelines` and `pipelines()`, after the queue is processed (`RenderSystems::Cleanup`) |
| `scene` | Every glTF scene is instanced and the lamps' lights are placed | `WorldInstanceReady` (bench.rs `SceneReady`) |
| `reflections` | A pack probe's cubemap has been taken and filtered twice (not with Solari, nor for a scene without a `[probe]`, nor with `BRT_STREET_PROBE=0`) | `street_probe::Capture::settled`, the same signal a plan's settle waits for |
| `raytraced_scene` | Under Solari: no mesh is left to convert for ray tracing | `SolariSceneProgress` |

When all hold, 10 more frames must pass with every condition still met, no
new texture, mesh or material uploaded and no pipeline added. A texture, mesh
or material that changes and is prepared
again, such as a lamp material at dusk, does not count. Shadow maps have no signal of their own: they are drawn every frame once their pipelines exist, so
"pipelines compiled, then 10 frames" covers them. The overlay then fades out
(0.4 s) and one line is logged, of this form (the times are made up, not
measured):

```
render ready after 21.4 s (assets 6.2 s, uploads 9.8 s, scene 10.1 s, pipelines 14.6 s, reflections 21.2 s; then 10 stable frames)
```

Each time is when that condition was last met. A condition can be met, then
unmet again by a later stage: uploads go pending again when the scene's
materials are fixed at instancing. If the scene is not ready within
`BRT_READY_TIMEOUT` seconds (120 by default), the screen says what is
still pending for 5 s and shows the scene anyway. The log has
`render not ready after 120.0 s, still pending: ...`. A capture plan and a
scripted benchmark stop there with exit code 3 and that list instead: their
pictures and timings never include the loading screen or a scene still
loading. A plan's `warmup_seconds` and `BRT_BENCH_WARMUP` count from the
handoff.

## Scenes and assets

Every scene is a pack ([`packs.md`](packs.md)). The repository ships the
Proving Ground (`assets/packs/proving-ground`). Official scene packs are not in
the repository: they are signed packs installed into `packs/<id>/` beside
`assets/` (`BRT_PACKS=<folder>` points at another folder). The environment
maps used without the atmosphere are in `assets/environment_maps/`.

### Scene textures live on the GPU only

Bevy's glTF loader keeps a copy of every texture in the main world by
default (`GltfLoaderSettings::load_materials` is
`RenderAssetUsages::default()`, both worlds, and the loader hands it to each
texture as its `asset_usage`). So a scene's textures were held twice: once in
GPU memory and once in ordinary memory. On a large dense test scene (since
removed) that was 1.75 GB of BC7 twice. On a GPU that shares its memory with
the CPU (Apple silicon, AMD APUs, Intel integrated graphics) both copies come
out of the same pool. There the copy cost as much GPU memory as the textures
themselves.

The demo loads every pack's glTF files with `load_materials =
RenderAssetUsages::RENDER_WORLD` (`gpu_only_textures` in `main.rs`). Bevy
uploads each texture and drops its pixels from the main world, which keeps
only the image's size and format. Nothing reads scene texels on the CPU:

- The material changes at load (`fix_scene_materials`, `stage_lamps`,
  `stage_translucency`) change `StandardMaterial` parameters, never images.
  A changed material is prepared again from the textures already in the
  render world; no texture is uploaded again.
- Solari reads meshes on the CPU, not textures. The other `Assets<Image>`
  users in the workspace (`clouds.rs`, `street_probe.rs`, Bevy's
  `GeneratedEnvironmentMapLight` for a pack probe's cubemap) work on images
  of their own, or read only an image's size.
- The prefiltered environment maps (`BRT_NO_ATMOSPHERE=1`) are loaded the
  same way (`ImageLoaderSettings::asset_usage`): only the GPU reads them.

The meshes keep their main-world copy (`load_meshes` stays at both worlds):
Solari reads them on the CPU and rewrites their vertex layout
(`make_mesh_raytraceable`).

A texture without a main-world copy cannot be uploaded again. Bevy's
renderer recovery (`RenderErrorPolicy::Recover`, which re-extracts every
asset after a lost device) would lose the scene's textures; the demo does not
use it (a lost device ends the run).

### Integrated-GPU profile

On an integrated GPU (or with `BRT_PROFILE=igpu`) the demo starts with
Shadow quality Low (2 cascades at 1024², a 60 m shadow distance), Lamp light
range Half and Cloud quality Low. Contact shadows start off on every GPU (6% of
the frame rate on the Iris Xe when on). On the Iris Xe these values took the
frame rate from 16.3 to 22.3 FPS (Vulkan, 1920x1200, a large dense test scene
since removed), measured when contact shadows were still on for discrete
GPUs. `BRT_PROFILE=full` starts with the discrete-GPU values; individual
`BRT_*` knobs always win. The Graphics menu changes each value live (see
"Shadows and detail" above).

### Direct drawing on Intel DX12

On an Intel GPU with DX12 the camera gets Bevy's `NoIndirectDrawing`:
meshes are drawn with plain draw calls instead of indirect, GPU-culled ones.
`BRT_DIRECT_DRAWING=0` or `1` overrides the choice on any GPU.

Bevy needs the first instance of an indirect draw in the shader, which on
DX12 takes a command signature that also sets root constants. Intel's driver
needs about 0.1 ms for each such call. Opaque meshes go out in a few
multi-draws, but every glass and transparent mesh is a call of its own. So
the glass pass alone took 8 ms on the Iris Xe (1 ms on Vulkan), on a large
dense test scene (since removed) with many panes:

| Iris Xe, 1920x1200, no upscaler | Indirect | Direct |
| --- | ---: | ---: |
| DX12, glass pass (GPU) | 8.0 ms | 1.4 ms |
| DX12, no AO | 15.8 FPS | 21.1 FPS |
| DX12, VBAO | 14.2 FPS | 18.3 FPS |
| Vulkan, no AO | 22.6 FPS | 23.5 FPS |

Direct drawing costs CPU time (recording 6.5 -> 10.6 ms on the Iris Xe,
5.4 -> 8.0 ms on the RX 6850M XT) and gives up GPU culling. So it stays off
where the GPU is not the limit. The RX 6850M XT pays 0.35 ms a frame for the
same indirect calls on DX12 and keeps them. It is off with
`BRT_OCCLUSION_CULLING=1`, which needs indirect draws.

A game on Bevy 0.20 can do the same: insert
`bevy::render::view::NoIndirectDrawing` on the camera when the adapter is
Intel's (`RenderAdapterInfo::vendor == 0x8086`) and the backend is DX12.

## Material handling

A pack's materials are used as its files give them. When a scene file is
instanced, `fix_scene_materials` sets only what Bevy needs:

- a cut-out card (leaves, petals, cloth) is double-sided and lit from both
  sides;
- the file's point lights reach as far as its pack says (`light_range`);
- in a file marked `lamps = true`, a lamp's glass and shade glow with the
  lamps (off by day, on as the sun goes; see "Sky, day/night, and moon");
- the file's own cameras and directional lights are taken out: the view and
  the sun are the engine's.

With translucency on (off by default), the cut-outs whose material names say
leaves, foliage, plants or curtains let light through (diffuse transmission
0.6) and receive transmitted shadows. A hedge or a tree with the sun behind it is then lit and not a dark
mass. Forged iron and lettering are cut-outs too and stay opaque. Each light
is worked out a second time for the far side of these surfaces; the
**Translucency** row switches it. It is off by default because the leaves'
brightness does not hold steady across the AO techniques and lighting
conditions (`remaining-work.md`, "Foliage translucency").

### Glass

Bevy draws what is behind a transmissive surface from a copy of the picture,
and `ScreenSpaceTransmission::steps` says how many such copies it takes. With
0 there is no copy and every transmissive pane is black. The demo takes 1
(`BRT_TRANSMISSION_STEPS`). Bevy multiplies what is seen through a
transmissive surface by its base colour, so glass authored with a near-black
base colour stays dark. Blended surfaces behind glass are not drawn (Bevy
issue 8742), and refraction needs a thickness that thin glass meshes do not
have.

### Auto exposure

The **Auto exposure** row (on by default) puts Bevy's `AutoExposure` on the
camera. It measures the picture and corrects it towards a target that
depends on how bright the picture was. There is a floor for dark pictures
(`BRT_AUTO_EXPOSURE_FLOOR`); a brighter picture keeps a third of what it has
over the floor, so a sunlit square stays brighter than a shaded street. The
exposure the day/night cycle or the slider sets is where the measurement
starts. A pack's `[view] exposure_range` limits how far it may move, and an
interior keeps the exposure its pack gives it ([`packs.md`](packs.md)).
`BRT_AUTO_EXPOSURE=0` starts without it.

Bloom is 0.04 (it was 0.12; Bevy's examples have 0.02). Lamp emission is not
scaled by the exposure, so with auto exposure raising a dark picture, 0.12
laid a haze over the whole picture.

### A pack's probe: what the scene reflects

The sky's environment map has no houses or walls in it. Everything glossy
reflects the horizon where a wall should be, by day and at night, and a wall
in the shade is lit by a sky it cannot see.

A pack's `[probe]` ([`packs.md`](packs.md)) asks for a cubemap of its own
scene, taken from the point it names and filtered at run time by Bevy's
`GeneratedEnvironmentMapLight`. It lights the whole scene from the player's
view as its surroundings, at the probe's `strength`: a pane shows what is
opposite it, and a wall in the shade gets the light the sunlit ground throws
back. At night the scene has its lamp-lit walls around it and not the night
sky's blue.

- It is one cubemap without parallax correction. A reflection is right in
  direction and only roughly right in place, and a spot far from the probe
  has the probe's surroundings.
- Until 2026-12-07 Bevy turned each reflected ray by its probe's box, size
  included. With a large box, glass magnified the scene about tenfold and
  leaves came out as blocks 10 to 15 pixels wide at 4K at any reflection
  resolution. The ray now keeps its world direction (`patches/README.md`,
  "`bevy_pbr` 0.20.1").
- Its faces follow the view: as many pixels across as the view is high, to
  the nearest power of two (2048 at 2160 lines, 1024 at 1080). The
  Graphics menu's **Reflection resolution** slider and `BRT_REFLECTION_RES` scale
  that from 25 to 100 percent (default 100). They were a fixed 256 until
  2026-12-07, and glass showed reflections in blocks. A new size takes a new
  cubemap, the way the first one is taken (a warm-up of three seconds, then
  the twelve faces of two cubemaps). The scene keeps its reflections
  until it is whole. At 2048 a face is drawn at about the cost of a
  1440p frame, and the cubemap with its filtered copy takes about 200 MB of
  GPU memory.
- Under an upscaler, Bevy 0.20 read the depth behind glass at the wrong
  place and showed this cubemap instead of the room behind the pane. It also blurred
  frosted glass over too wide a share of the picture, and marched contact
  shadows over the wrong part of the depth buffer (`patches/README.md`,
  "`bevy_pbr` 0.20.1"). Measured against TAA at 4K over 27 views of a large
  dense test scene since removed (inside and out, by day, at dusk and at
  night), DLSS, FSR 3.1 and FSR 1 at Quality differ in 0.08% to 0.82% of
  pixels by more than 20 levels. The differences are at edges, in foliage
  and on the smallest lights.
- The sun's and the moon's discs are covered in the capture. They are the
  light the scene already has from its directional lights, and the sun's
  disc is too bright for the picture's format: with it the filtered cubemap
  was speckle.
- The covers do not hide the sun's reflections: in window glass, metal and
  paint the sun was a thousand times brighter than any lit surface. Until
  2026-12-07 those few texels went into the filter as they were. They came
  back as hot spots that every bumpy surface picked up as glints, in the
  shade as much as in the sun, since an environment light knows no shadows.
  Everything looked metallic. As the camera jitter moved the normal maps
  under the glints, they jumped every frame. Sun shadows did not cause it;
  they only darkened what the glints sat on, which is why switching them off
  hid it. Solari, which does not use the cubemap, had none. Each face is now
  copied into the cubemap with its texels held under 16 in the capture's own
  units (a sunlit white wall is about 1; colour kept). Measured still at 4K
  under TAA (RTX 4090) on a street view of a large dense test scene since
  removed, the mean frame-to-frame change of the picture fell from 0.24 to
  0.08 (0-255 luminance), and on the upper windows from 1.16 to 0.07. That is
  the same as with no cubemap at all. Ceilings of 4 and 64 give the same
  picture brightness. With the hot spots gone, the picture is darker than
  before at a fixed exposure (about 30%). That light was the sun counted a
  second time.
- It is taken twice while the scene loads (the second has the first one's
  light in it). It is taken again when the light has changed: the sun has turned 15
  degrees (4 when it is low), the lamps have come on or gone off, the
  exposure was set by hand. In between it is dimmed and brightened with the
  sun's height. A face costs the frame it is drawn in about as much again
  (the sun's shadow maps are drawn for that view too: 14 to 30 ms on the RX
  6850M XT). So later cubemaps are taken a face at a time with seven frames
  between, at most one cubemap in two seconds. With a steady light it costs
  nothing. With the day cycle running, on the large test scene, the average
  frame rate was 3% lower (71 against 74 FPS) and the 1% low 48 against 64;
  through dusk, the worst case, 60 against 64.
- Under Solari it is not taken: the rays find the scene themselves.

`BRT_STREET_PROBE=0` leaves it out.

## Known issues / current limits

- A pack probe's reflections come from one cubemap: right in direction,
  roughly right in place, and the probe's surroundings wherever you are.
- With the day cycle running, a new cubemap of a pack's probe is taken every
  few seconds: six single frames that take about twice as long. It shows in
  the 1% low of a run through dusk. On a large dense test scene (since
  removed) the 1% low was 36 FPS against 64 without the cubemap on the
  RX 6850M XT (average 84 against 89), and 7 against 15 on the A18 Pro.
  `BRT_STREET_PROBE=0` leaves it out.
- With auto exposure on, the picture takes a second or two to settle after a
  jump between a bright and a dark place (stepping in from outside).
- Walk mode has floor clamping only. It does not collide with walls, curbs,
  steps, or props; use Fly mode to reach upper floors.
- While the day/night cycle runs, the manual sun sliders are overridden by the
  cycle; dragging one disables the cycle and returns manual control.
- With cloud shade on, a cloud shades the whole scene at once (no shadow
  edge crosses it) and the clouds are not in the sky light. A screenshot then
  depends on where the clouds have drifted to. It is off by default, so
  pictures match from run to run; the sky itself still shows the clouds
  (`BRT_CLOUDS=0` for an empty sky).
- Leaves, plants and curtains do not let light through by default. With
  translucency on (the menu's row, `BRT_TRANSLUCENCY=1`) their
  brightness depends on the light behind them and does not hold steady
  across the AO techniques and lighting conditions. It is not part of the
  benchmark (`remaining-work.md`).
- Solari is slow, and grainy without a denoiser. It does not run on DX12 or
  on the Iris Xe, leaves the trees without shadows, and on the A18 Pro lights
  with the sun only (see Solari above). Under it
  the scene is darker in the shade than rasterised: the sky light is traced,
  and the rasterised picture's light probe is not used.
- CORTAO is the demo's AO since 2026-12-06 (it was Bevy VBAO). It costs the
  least and, of the three techniques measured against it, is the closest to
  ray-traced occlusion (README, "Measured against ray-traced occlusion"). Its 16 rays are noisier than VBAO
  before the temporal filter: its seed changes every frame and TAA or an
  upscaler resolves it, so with anti-aliasing off the noise shows. `O` cycles
  to VBAO, CACAO, HBAO and Off.
- FSR 3.1 requires static DXC on DX12. `full` enables it; a build without DXC
  will report FSR unavailable on DX12.
- DLSS runtime discovery is described in [`shipping.md`](shipping.md). When
  launching the executable directly, set `CARGO_MANIFEST_DIR` to the workspace
  root or copy `nvngx_dlss*.dll` next to it.
- DLSS here means Super Resolution, Frame Generation (x2) and Ray
  Reconstruction (as Solari's denoiser). Multi-frame generation is not
  wired in. A build with the `dlss` feature downloads Ray Reconstruction's library
  (`nvngx_dlssd.dll`) with the rest of the SDK, and `cargo xtask dist` packages
  it. Without the library, Ray Reconstruction runs where NVIDIA's driver has
  its own copy, and reports "runtime not found" elsewhere.
- A large pack is a slow first load and several GB of GPU memory. The
  textures are held on the GPU only (see "Scene textures live on the GPU
  only" above); the meshes are in memory twice.
- **DX12 used to be 2-4x slower than Vulkan** because Bevy turned bindless
  materials off on DX12. The workspace patches Bevy for that
  (`patches/README.md`): on a large dense test scene (since removed) AMD DX12
  went from 35 to 70 FPS. The Iris Xe on DX12 went from 4.7 to 15 FPS with
  that, and to 21.1 FPS (driver 32.0.101.7095) with reused upload buffers in
  the `wgpu-hal` patch and direct drawing (above). Vulkan was 22.6 FPS there
  and is still the launcher's default.
- **XeSS on the Iris Xe needs Intel's own driver bound to the GPU.** The
  ASUS driver 31.0.101.3962 returns `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`.
  Installing Intel's driver is not enough on the validation laptop. The ASUS driver
  matches the GPU's full hardware id, so Windows ranks it higher. Windows
  Update put it back about a minute after Intel's installer finished
  (2026-12-04, `setupapi.dev.log`: two "Install Windows Update driver"
  sections run by `wuaucltcore.exe`; Optimus and XG Mobile switching do not
  pick drivers). While the ASUS package (`oem32.inf`) is in the store it
  stays best-ranked, so any later reinstall of the device brings it back;
  `-RemoveOlder` deletes it. Intel's 32.0.101.7095 stays in the driver
  store. Run `scripts/use_latest_intel_driver.ps1` from an elevated
  PowerShell to bind it (`-WhatIf` only reports). With 32.0.101.7095 bound
  (2026-12-05), XeSS runs on Intel DX12. The CACAO + FSR 3.1 GPU hang seen on
  that driver on 2026-12-04 no longer reproduces now that frames are short,
  so FSR 3.1 is available there too (see `docs/support_matrix.md`).
- On the Iris Xe, FSR 3.1 Quality costs about as much GPU time as it saves.
  On a large dense test scene (since removed) the main pass dropped from 19
  to 11 ms, but the frame rate stayed at ~21 FPS.

## Validation

Validated on the RTX 4090 at 1600x900, Windows 10, NVIDIA 580.88, Bevy 0.20.1:

| Backend | Scene | VBAO/Off | CORTAO | FSR 3.1 | DLSS | FG |
| --- | --- | --- | --- | --- | --- | --- |
| Vulkan | Loads | Works | Works | Works | Works | Works |
| DX12 | Loads | Works | Works | Works with static DXC | Works | Works |

See [`support_matrix.md`](support_matrix.md) for the full feature/platform
matrix. A performance matrix (every GPU and backend, every AO technique and
upscaler, one fresh process per cell) is made with
`scripts\bench_matrix.ps1 -GpuTimings`; `scripts\bench.ps1` and
`scripts\validate.ps1` run one cell and take `-Scene <pack id>` (the Proving
Ground by default).

### Measuring

- Measure on an idle machine. An integrated GPU shares its power budget with
  the CPU, so a compile in the background lowers its numbers.
- A dev build on DX12 loads the D3D12 debug layer when Windows Graphics Tools
  are installed: set `WGPU_VALIDATION=0` for timing, or time the `dist` build.
- Screenshots depend on where the clouds have drifted: set
  `BRT_CLOUD_SHADE=0` and `BRT_AUTO_EXPOSURE=0` for pictures that must match.
- The benchmark presents without vsync; playing presents with it.
  `BRT_PRESENT=vsync|immediate|mailbox` fixes the mode.
- GPU tests: `cargo test --workspace -- --test-threads=1`
  (`WGPU_ADAPTER_NAME` picks the GPU). Run in parallel, the picture-comparison
  tests can fail at random.
- Say which GPU and API a number was measured on, and which targets were not
  run.

## License / attribution

The San Giuseppe Bridge HDRI is by Greg Zaal / Poly Haven, CC0; the two
prefiltered environment maps made from it come from
DGriffin91/bevy_bistro_scene (Apache-2.0), see
[`../assets/environment_maps/ATTRIBUTION.md`](../assets/environment_maps/ATTRIBUTION.md).
Each pack carries its own licence and attribution files
([`packs.md`](packs.md)). See
[`../THIRD_PARTY_LICENSES.md`](../THIRD_PARTY_LICENSES.md).
