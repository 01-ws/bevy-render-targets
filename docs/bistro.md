# Bistro demo scene

The primary scene for the renderer feature work is the **Amazon Lumberyard
Bistro** exterior, using the qian-o glTF 2.0 + KTX2 conversion.

## One bundle, vendor-neutral by default

`bistro_demo`'s default features are `upscaling` + `dxc` + `fsr4` + `xess` +
`solari`, so
an AMD or Intel checkout gets FSR 3.1/4 and XeSS on DX12, and FSR 3.1 on
Vulkan, without downloading the NVIDIA SDK. The vendor DLLs are not in the
repository: on Windows x64 the default build provisions the pinned FSR 4 and
XeSS runtimes into `target/vendor-runtimes/` (`auto-install`, see
[`fsr4.md`](fsr4.md) and [`xess.md`](xess.md)), where the demo finds them;
`vendor/README.md` says how to get them by hand and stage them with
`scripts/stage_vendor_runtimes.ps1`. A single build contains:

- AO: CORTAO, Bevy VBAO, CACAO, HBAO, Off
- Upscaler: Off, FSR 3.1, FSR 4 (DX12), XeSS (DX12)
- Quality: Native AA, Quality, Balanced, Performance, Ultra Performance
- TAA when no upscaler is active

DLSS and DLSS frame generation remain available in the `full` build:

```powershell
cargo run -p bistro_demo --release --features full
```

```powershell
# Build and launch with assets + DLSS paths set correctly
powershell -ExecutionPolicy Bypass -File scripts/run_bistro.ps1

# Or launch the existing release build without rebuilding
powershell -ExecutionPolicy Bypass -File scripts/run_bistro.ps1 -NoBuild
```

The script builds `bistro_demo`, sets `BEVY_ASSET_ROOT` and
`CARGO_MANIFEST_DIR` to the workspace root, and launches the release binary.
Set `$env:WGPU_BACKEND = "dx12"` before running it to use DX12.

`dxc` enables Bevy's statically-linked DXC, which lets FSR's subgroup shaders
compile on DX12. The default build does not enable DLSS. `full` adds DLSS; its
SDK is downloaded under `target/` at build time. See
[`shipping.md`](shipping.md).

Other builds:

```powershell
# FSR only, no DXC (FSR falls back to off on DX12)
cargo run -p bistro_demo --release --no-default-features --features upscaling

# AO only, no upscaler
cargo run -p bistro_demo --release --no-default-features
```

## Controls

| Input | Action |
| --- | --- |
| `O` | Cycle AO: CORTAO -> VBAO -> CACAO -> HBAO -> Off (staged: see "Applying settings") |
| `U` | Cycle upscaler: Off -> FSR 1 -> FSR 3.1 -> FSR 4 -> DLSS -> XeSS -> MetalFX (staged) |
| `Y` | Cycle upscaler quality (staged) |
| `F` | Toggle frame generation (staged) |
| `Enter` | Apply the staged changes (the **Apply** button) |
| `1` / `2` / `3` | Static cameras Bookshop / Courtyard / Le Paris Club |
| `N` | Swap day and night: the sky moves 12 hours on over 4 seconds (the Level menu's **Go to night / Go to day** button does the same) |
| `L` | Switch the lighting: Raster <-> Solari (raytraced; only where it can run, see Solari below; staged) |
| `H` | Hide/show the menu bar |
| `F1` | Hide/show the performance overlay (the Debug menu's **Performance overlay** row) |
| `F12` | Save a screenshot (see Benchmark mode for where) |
| `Alt+Enter` | Toggle borderless fullscreen / windowed (staged; kept once confirmed) |
| `Alt+F` | Cycle Static -> Walk -> Fly -> Walk; from a static camera the first press enters Walk |
| `Esc` | Pause menu: Resume, Run benchmark or Quit to desktop. Releases the mouse; Resume returns to the previous camera mode |
| Mouse + WASD/QE | Free camera (hold right mouse to grab the cursor) |
| Menu bar | A heading opens its menu: one row per setting with `<` `>` arrows, and sliders; wheel scrolls |

CLI arguments are deliberately limited to startup/immutable choices:
`--backend`, `--width`/`--height`, `--no-normals`, `--flat-materials`,
`--fake-gi`, `--benchmark`, and `--lock <names>` (render targets this run does
not offer, e.g. `--lock dlss,solari,framegen`; see "Locking targets out" in the
README). Everything that can be changed while running is in the menus; it does not need a CLI flag. Run `cargo run -p bistro_demo --release --
--help` for the short list.

The **menu bar (top centre)** holds every setting, in five menus: General,
Level, Graphics, Display and Debug. A heading opens its menu under it and
closes the one that was open; a second press closes it. All menus are closed
at the start (`BISTRO_MENU=graphics`, or another menu's name, opens one, for
screenshots). Each setting is one row, as in a game's settings menu: its name
on the left and its value between two arrows on the right
(`Anti-aliasing (U)   < FSR 3.1 >`). The arrows, and a click on the value,
step through the values and go round at the ends.

**Only what this run can use is listed.** The rows read
`RendererCapabilities`, so a value appears when the GPU, the driver and the
graphics API have it and the application has not locked it: on the
RX 6850M XT under Vulkan the anti-aliasing row goes TAA, FSR 1, FSR 3.1, XeSS
and has no DLSS or MetalFX; under DX12 FSR 4 joins it; on the RTX 3050 Ti DLSS
does. A row with nothing to choose is not shown at all (the Lighting row on
the Iris Xe, frame generation with an upscaler that has none). A value that
was asked for from outside and cannot run (`BISTRO_UPSCALER=dlss` on an AMD
GPU) is not shown either: the row shows what runs in its place (`TAA`) and a
line under it says in orange what was asked for and why it is not running.
Nothing else is put in its place.

Values are the technique's name and nothing more (`TAA`, `FSR 3.1`, `VBAO`,
`Solari`).

| Menu | Rows |
| --- | --- |
| General | **Camera mode** (Static, Walk, Fly), **Static camera** (the five named street cameras and two inside the bistro), and the keys |
| Level | **Day cycle**, the **Go to night / Go to day** button, **Auto exposure** (see "Glass and the room behind it"), sliders for sun intensity, azimuth and elevation, ambient brightness, IBL intensity and exposure; **Lamps** (the practical point lights), **Clouds**, **Cloud shade** (clouds dim the sun; off by default) and the cloud cover slider |
| Graphics | **Anti-aliasing** (TAA, then the upscalers from FSR 1 up), **Upscaler quality**, **Frame generation**; **Ambient occlusion** with the selected technique's quality and resolution rows and sliders; **Lighting** (Raster, Solari), and with Solari **Denoiser** (Off, SVGF, DLSS RR, MetalFX Denoiser: those this GPU runs) and **ReSTIR**; **Sun shadows**, **Shadow quality**, **Contact shadows**; **Lamp light range**, **Cloud quality**, **Translucency** (leaves and curtains let light through; off by default), and sliders for reflection resolution and bloom |
| Display | **Window** (Windowed, Fullscreen; `Alt+Enter`), **VSync** (On, Off), **FPS limit** (Off, 30, 60, 90, 120, 144, 165, 240) |
| Debug | **Performance overlay** (`F1`), **Position readout**, and passes switched off to see what each adds: **Bloom**, **Glass transmission** (without it a pane is black), **Street reflections** (the street cubemap; without it the street has the sky's light only), **CORTAO buffer** (Picture, Occlusion, Bent normals; while CORTAO runs). They are not settings: the scene is meant to be seen with every pass on |

With Solari the Ambient occlusion rows are not shown: Solari traces the
occlusion and no screen-space technique runs. Shadow quality and Contact
shadows are not shown either: Solari traces the sun's shadows. Choosing a
denoiser sets ReSTIR to what that denoiser was measured best with
(`docs/solari-denoising.md`); the ReSTIR row changes it from there. While DLSS
RR or the MetalFX Denoiser runs there is no Anti-aliasing row, because both
anti-alias and upscale themselves: the Upscaler quality row is the denoiser's
quality, and Native AA is full resolution.

A line appears under the Anti-aliasing or Lighting row only when there is
something to report: the vendor runtime's version (XeSS, FSR 4), or why the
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
Low and Half on an integrated GPU (`BISTRO_PROFILE=full|igpu` picks the
class). Contact shadows start off on both. Any `BISTRO_*` variable you set
still wins over these values.

Contact shadows are off by default because they darken the same crevices,
contacts and leaves that ambient occlusion darkens: with an AO technique on,
those places were darkened twice. Le Paris Club, 4K, RTX 4090, CORTAO, scene
pixels only: the sun's contact shadows made 1.6% of the pixels more than 20
levels darker, and drew a hard line along the step's edge. Full detail had them
on until 2026-12-07. With **Contact shadows: Sun** the picture is the old Full
one again (0.007% of pixels more than 20 levels off).

**VSync and the FPS limit** (validated with PresentMon, RTX 4090, 120 Hz
panel): vsync on presents at 120.0 frames a second, every frame 8.33 ms apart;
a 90 limit with vsync on, 90.0; a 60 limit with vsync off, 60.0, frames 16.3 to
17.1 ms apart. The limiter waits out each frame's share of a second on the main
thread, sleeping and then spinning the last 1.5 ms. A benchmark runs without
vsync and without the limit, and puts both back after.

### Applying settings

Changes that rebuild GPU resources are **staged** and made together with one
**Apply**, as shipped games do. Before 2026-12-10 each press made its change at
once; a player browsing the menu flipped an upscaler, its quality, Solari, its
denoiser and frame generation in quick succession, each rebuilding GPU
resources, and one such session hung the GPU (a driver TDR) and lost the
desktop.

| Rows | How they change | Why |
| --- | --- | --- |
| Anti-aliasing, Upscaler quality, Frame generation | Staged | The upscaler's SDK context (DLSS, XeSS, FSR: hundreds of MB at 4K), the render size and every target at it, optical flow and the presenter's frames |
| Ambient occlusion, AO resolution (CACAO, HBAO, CORTAO) | Staged | The technique's targets and pipelines; the resolution is the targets' size |
| Lighting, Denoiser, ReSTIR | Staged | Solari's scene and working set (1 to 2 GB), the denoiser's targets, ReSTIR's reservoirs |
| Reflection resolution (slider) | Staged | Reallocates the street cubemap (up to 200 MB with its filtered copy) |
| Window, VSync | Staged, then confirmed | The output size and the swapchain; a new present mode makes the swapchain again |
| AO quality rows | At once | Sample counts in a uniform: nothing is reallocated |
| Sun shadows, Shadow quality, Contact shadows | At once | Bevy resizes a shadow map of at most 48 MB in place; the rest are flags |
| Lamp light range, Cloud quality, Translucency, Lamps, Clouds, Cloud shade, Day cycle, Auto exposure, the camera rows, FPS limit | At once | Uniforms, lights and flags; the FPS limit is the CPU waiting |
| Debug: overlays, Bloom, Glass transmission, Street reflections, CORTAO buffer | At once | Small targets at the render size; street reflections keeps its cubemap and only stops the probes reading it |
| Every other slider | At once | Uniforms |

The keys follow the same rule: `U`, `Y`, `F`, `L`, `O` and `Alt+Enter` stage.

- A staged row shows both values in orange: `TAA -> FSR 3.1`. The arrows,
  and a key pressed again, step on from the staged value, and the rows show
  what will run (a staged FSR 3.1 offers Frame generation; a staged Solari
  hides the AO rows). Stepping back to the running value unstages it.
- While anything is staged a panel at the bottom of the screen lists it
  (`Anti-aliasing: TAA -> FSR 3.1`) with **Apply (Enter)** and **Revert**.
- The GPU memory gate prices the **whole staged set at once**
  (`GpuMemoryGate::price`), the same walk it makes the frame after: Solari
  and frame generation that each fit alone but not together are refused, and
  a window going fullscreen first takes what the view grows by. Where the set
  does not fit, the panel says why in orange ("Does not fit in GPU memory:
  Solari: needs about 1.6 GB of GPU memory; 0.4 GB free") and Apply stays off.
- Apply makes every staged change in one frame, in a safe order: what
  switches something off or makes it smaller first (frame generation before
  its upscaler, the denoiser before Solari, a window going back to windowed),
  then what switches on (Solari before its denoiser, the upscaler before its
  quality and frame generation), then a window going fullscreen, then vsync.
- A display change (Window, VSync) is **kept only once confirmed**: after
  Apply, "Keep these display settings? Reverting in 15 s" with **Keep** and
  **Revert**. No answer puts the display back as it was. Apply is off while
  the question is open.

Capture plans and benchmarks set what they need directly on the camera and
the resources: none of this is in their way, and their changes are made at
once. `BISTRO_MENU_FUZZ` (below) uses the staged flow by default.

**The settings file.** Applied settings (not staged ones, and a display change
only once kept) are saved half a second after the last change, and on a clean
exit, to `settings.toml` in the platform's config directory:

| Platform | File |
| --- | --- |
| Windows | `%APPDATA%\Bistro\settings.toml` |
| macOS | `~/Library/Application Support/Bistro/settings.toml` |
| Linux and others | `$XDG_CONFIG_HOME/bistro/settings.toml`, else `~/.config/bistro/settings.toml` |

`BISTRO_SETTINGS_FILE=<path>` uses another file; `BISTRO_SETTINGS_FILE=off`
none. The file is TOML with a `version` (1); `[graphics]` holds the Graphics
menu's rows and the reflection resolution, `[display]` the window, vsync and
FPS limit, `[level]` lamps, clouds, cloud shade and auto exposure, `[debug]`
the performance overlay. The other sliders tune the scene and are not kept.
An entry this build does not know, or a value it cannot read, is ignored with
a warning in the log, and the rest is used. At start the command line and the
`BISTRO_*` variables win over the file, and the file over the defaults; an
entry a variable sets for the run is not written back (the file keeps its own
value). **Capture plans, scripted benchmarks, `--benchmark`,
`BISTRO_MENU_FUZZ` and `BISTRO_DETERMINISTIC` neither read nor write the
file** and never start in safe mode: they set what they need themselves.
Nothing is written while Esc > Run benchmark runs either.

**Safe mode.** A marker, `session.running` beside the settings file, is
written as the demo starts and removed on a clean exit (Quit, closing the
window). If it is there at the next start, the last run crashed, hung or was
killed: that run starts with safe settings (raster lighting, TAA, no frame
generation, CORTAO, a window at the size asked for) instead of the file, and
a line under the menu bar says "The last session did not end cleanly; started
with safe settings. Your saved settings are kept: **Restore**". Restore puts
the light settings back at once and stages the heavy ones and applies them
(priced like any Apply; a display change is confirmed). The file is not
written until Restore or an Apply. A `BISTRO_*` variable still wins in safe
mode. `BISTRO_NO_SAFE_MODE=1` skips the check and the marker, for automation
that wants neither.

Known gap: on macOS, Cmd-Q and Dock > Quit end the process without a clean
exit (winit does not turn the application-terminate event into a window
close), so the next start is in safe mode. Esc > Quit and closing the window
are clean on every platform.

The **performance overlay (top left)** replaces the original Bistro help
overlay. It shows smoothed FPS, frame time in milliseconds, and an 88-frame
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
each pixel it marches the depth buffer in several screen directions, finds how
high the geometry within the radius rises above the surface, and takes the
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

On the RX 6850M XT (Vulkan, 1600x900, Courtyard camera, 2026-12-06) it takes
0.46 ms of GPU time at half resolution and 0.88 ms at full, next to 0.68 ms
for CACAO (half resolution) and 0.38 ms for CORTAO (half resolution) in the
same runs. Its occlusion is softer than the others': it spreads further from a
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
- **Fly**: the normal 6-DOF free camera.

The 1/2/3 keys and the **Static camera** row select a fixed view and stop
free movement. `Alt+F` leaves that and cycles Walk -> Fly -> Walk; from Static
the first press enters Walk. `Esc` opens the pause menu and releases the mouse; Resume (or `Esc` again) returns to the mode you were in.
Selecting a static camera again locks movement.

The static cameras are Bookshop, Courtyard, Le Paris Club, Terrace and
Archway on the street, and Bar and Dining room inside the bistro. The street
cameras' positions and yaw are from the validation captures; their height and
tilt match the old Street reference preset. The two inside (since 2026-12-06)
are the views the dining room was checked from: the bar and the laid tables
from beside the door, and the room from its far end, looking at the door and
the windows of both fronts. They are left out with `BISTRO_NO_INTERIOR=1`. The menus also
has explicit Static / Walk / Fly buttons. Walk mode is intentionally simple: it
has floor clamping but no wall, step, or prop collision yet.

## Ray-traced AO reference

`BISTRO_AO_REFERENCE=1` with CORTAO selected (the default) replaces the ambient occlusion
in the picture with one traced against the scene's triangles: four
cosine-weighted rays per pixel and frame, as long as CORTAO's radius, averaged
while the camera stands still (the average starts 90 frames after the last
mesh joined the scene and starts again when the camera, the radius or the
scene changes). Cut-out materials are tested against their alpha, so a hedge
is leaves and not solid cards. The occlusion goes where CORTAO's would, so the
rest of the picture is lit exactly as with any AO technique, and a screenshot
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
blocks: the blotches are too large for a temporal filter to average away,
and under an upscaler it traces a third of the output resolution, so the
occlusion read as noise. It stays available in the menus and as
`BISTRO_CORTAO_HALF=1`. CACAO runs at full resolution in the demo for the
same reason (`BISTRO_CACAO_HALF=1` for half). Measured still at 4K under TAA
in the Bookshop view (RTX 4090, 2026-12-07), the mean temporal deviation in
the bakery window and the electrical box beside it was 0.14 for CORTAO at
full resolution against 0.40 to 0.48 at half, and 0.26 to 0.40 for CACAO at
full resolution against 0.39 to 0.54 at half (0-255 luminance; 0.05 with no
AO). The demo advances CORTAO's `random_seed` once per
rendered frame (`FrameCount`). It used the clock (`elapsed × 60`) before
2026-12-07, which at 120 FPS changed the noise every second frame and made
AO-darkened surfaces shake under TAA and every upscaler.

## Path-traced Solari reference

`BISTRO_SOLARI_REFERENCE=1`, with the Lighting row on Solari and no upscaler,
replaces Solari's real-time picture with `bevy_solari`'s path tracer: one
sample per pixel and frame, averaged while nothing changes (the camera, the
exposure, the lights, the scene), under exactly the scene, lights, sky and
exposure Solari has. Solari's pass, its denoisers and TAA are off while it
draws. It is the ground truth Solari is measured against; a capture plan
runs it with `reference = "pathtraced"` and waits for a number of samples
(`scripts/plans/solari-reference.toml`; `docs/capture-plan.md`,
"Path-traced reference", also lists what it cannot share with Solari's
picture: cut-out leaves, glass). Like the AO reference it is a measuring
tool and not in the menus.

## Sky, day/night, and moon

The demo uses Bevy 0.20's built-in `Atmosphere` (physical sky, sun disk, and
atmosphere-driven IBL), not the old `bevy_atmosphere` example crate. It is on
by default; `BISTRO_NO_ATMOSPHERE=1` falls back to the static San Giuseppe
environment map.

The sky has one sun, placed either by hand (the sun sliders) or by a clock:

- **Go to night / Go to day** (`N`, next to "Lighting: show") moves the sky 12
  hours on over 4 seconds. From a hand-placed sun the clock starts where that
  sun is, so nothing jumps, and it stops again afterwards: a second press
  comes back to the same sun and the same exposure.
- **Day cycle** (in the lighting section) runs the clock: a 240-second day
  (`BISTRO_DAY_SPEED` sets hours per second, 0 holds the clock). It also
  starts from the current sun.
- Dragging the sun or exposure sliders hands the sky back to the sliders;
  while the clock owns it, those sliders follow the live values.

Under the clock the sun is the same light as on a hand-placed sky: Bevy's
atmosphere already reddens and dims the sun near the horizon, for the sky and
for everything it lights, so the demo does neither. (Until 2026-12-06 the
cycle tinted and dimmed the sun a second time, which turned sunsets and the
scene under them a muddy orange-brown.) The demo only fades the sun out below
the horizon, moves the exposure (EV100 13.5 by day, 6.0 at night, so the lamps
light the street instead of being washed out), and switches the lamps on at
dusk. The moon is always the second light, opposite the sun; the two
crossfade through twilight instead of switching at a threshold.

The lamps follow the sun's height on a hand-placed sky too: they are off by
day and come on as the sun goes down (until 2026-12-06 a hand-placed sun
left them on at any hour; `BISTRO_LAMPS_BY_DAY=1` is that behaviour). With a
hand-placed sun the exposure is whatever the slider says, which is the main
difference left between the two modes. A moving sun also makes every shadow crawl; that comes with a
four-minute day.

The source glTF contains emissive lamp glass but no punctual lights, so the
demo adds real point lights at the street-lamp, interior ceiling/wall-light,
and shop-spotlight positions. Materials are matched by name (`Emissive_StreetLight`,
`Spotlight_Glass_Emissive`, `Paris_Ceiling_Lamp`, `Paris_Wall_Light_Interior`,
`Lightbulb`, and the lanterns) and overlapping emissive pieces are collapsed
into one light per physical fixture: about 62 exterior and 15 interior lights.
Lamp-glass materials are also forced into HDR emissive, so with bloom the
fixtures visibly glow instead of just showing a flat orange surface. That is
what makes the lamps illuminate the street and the interior at night, while the
moon stays dim (30 lux) so it does not wash the practical light out.

A lamp that is off shows white glass. The scene's lamp glass has a black base
colour (`Emissive_StreetLight_BaseColor` is a constant opaque black): it was
made to be seen lit, where the emission is all there is to see. Switched off
it was a black shape. The demo gives the glass of the street lamps, lanterns,
spotlights and bulbs the colour of opal glass (non-metal, roughness 0.35), so
daylight shows a lamp and the emission still covers it when the lamp is on.
`BISTRO_LAMP_GLASS=0` keeps the scene's own base colour.

### Clouds

Volumetric clouds are part of the demo (`crates/bistro_demo/src/clouds.rs`
and `clouds.wesl`), on by default:

- A dome around the camera is drawn in the transparent pass; its fragment
  shader marches a cloud layer between 1.5 and 3.7 km and blends the result
  over Bevy's atmosphere. The sky, the sun disc and the moon stay Bevy's, and
  only sky pixels are shaded, because everything else is in front of the dome.
- The shapes come from a 64x64x64 tileable noise texture (Perlin-Worley shape,
  Worley detail, two Perlin fields for where the clouds are and how high they
  reach) generated on the CPU at startup, in a background task; the clouds
  appear a moment after the scene.
- They are lit by the scene's sun and moon. The demo reddens and dims each
  light by the air between it and the cloud layer, so clouds turn pink at
  sunset, stay lit a little after the ground has lost the sun, and are moonlit
  at night. They follow the day cycle and the day/night swap with no state of
  their own, and the sun and moon cross over without a pop.
- The wind carries them at about 60 km/h.
- **Cloud cover** (lighting section) goes from a clear sky (0) to overcast
  (1); the default is 0.45.
- The view ray takes 28 steps (16 on the iGPU profile), each with 4 (3) more
  toward each light. The start of each ray is offset per pixel; with TAA or a
  temporal upscaler the offset changes every frame and is averaged away,
  otherwise it stays fixed.

Cost, at 1920x1200 without an upscaler: about 1% of the frame rate in the
street (little sky in view) on every GPU measured; with the sky filling most
of the picture 1.5 ms on the RX 6850M XT and 3.5 ms on the Iris Xe. Numbers
are in the performance baseline.

By default the clouds are sky and nothing else: they do not change any light
in the scene. The drifting layer would make every lighting and AO comparison
depend on where the clouds happen to be, so the scene's light is held
constant. The dome is drawn on a render layer of its own, which the player's
view draws and the street's cubemap camera does not.

**Cloud shade** (the Level menu's row under **Clouds**, `BISTRO_CLOUD_SHADE=1`) is
the opt-in demo of clouds shading the scene, off by default like Solari. With
it on, what the cloud layer lets through from the sun to the scene is worked
out on the CPU from the same noise the clouds are drawn from, every frame,
and dims the sun's light: to a quarter under a thick cloud, which stands for
the light a cloud scatters down. The dining room's daylight follows, and the
street's cubemap is retaken with the clouds in it. It is one number for the
whole scene, not a shadow with an edge that crosses the square: the scene is
150 m across and a cloud is kilometres. At the default cover of 0.45 the sun
is out about two thirds of the time.

Limits with cloud shade on: under a cloud the shadows get fainter, not
softer; the light a cloud takes from the sun is not given to the sky light;
and the clouds are not in the sky light or in the sky map's reflections,
which come from Bevy's atmosphere (the street's cubemap has them).

### Solari (raytraced lighting)

`L`, or the Graphics menu's **Lighting** row, switches the camera between the
rasterised lighting (shadow maps, the lamps as point lights, sky light from
the atmosphere) and **Solari**, Bevy 0.20's raytraced direct and indirect
lighting (`bevy_solari`). `BISTRO_LIGHTING=solari` starts with it. The
switch is `RenderFeatures::lighting` in `bevy_render_targets`
(`crates/bevy_render_targets/src/solari.rs`), next to the AO and upscaler
selections; the demo only adds what is said about the lamps below.

Under Solari:

- Opaque surfaces are drawn deferred and lit by rays: the sun and the moon
  with traced shadows, the sky, light bounced off the scene, and every
  surface that emits light.
- **The lamps light the street through their glass.** Solari has no point or
  spot lights (Bevy 0.20), and it reads a material's emission as radiance
  that the camera's exposure applies to. So while Solari is on the demo
  multiplies the emission of the lamp glass and bulbs by 2000 (tens of
  thousands of nits, about what the point lights give) and of the shop signs
  by 150. The 77 point lights stay, and still light glass and other blended
  surfaces, which are drawn forward.
- The sun's shadow maps are not drawn, and the selected AO technique is kept
  but its pass is not run: Solari traces both.
- Rays treat every surface as opaque. Glass and transmissive surfaces are
  therefore not in the raytraced scene (light passes through them), and
  neither are cut-out surfaces, the Bistro's leaves: a leaf card would block
  rays as its whole quad and a tree would be a solid, black blob. Trees and
  hedges cast no shadow under Solari and are not shadowed.
  (`SolariSceneRules::masked_block_rays` puts them in.)
- Leaves and curtains do not let light through (the Translucency row has
  no effect): a translucent surface is drawn forward, where the sun and the
  lamps light it without shadows, and next to ray-lit walls the hedges
  glowed in the shade and at dusk.
- ReSTIR (reuse of light samples between pixels and frames) is on without
  a denoiser and off with one, where it costs half the frame rate and adds
  nothing to the picture, still or moving (`docs/solari-denoising.md`).
  `BISTRO_SOLARI_RESTIR=0|1` sets it.
- A denoiser takes the grain out: **SVGF** (this workspace's own filter,
  wherever Solari runs), **DLSS RR** (NVIDIA) or the **MetalFX Denoiser**
  (Apple, macOS 26 or later). The last two also upscale. The Graphics menu's
  Denoiser row lists those this GPU runs; `BISTRO_SOLARI_DENOISER=svgf`,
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
| Apple A18 Pro | Metal | Runs, but not offered: about 1.6 FPS fullscreen, 15+ FPS only in a small window (640x360 to 720x406) with a denoiser (SVGF or the MetalFX denoiser, about 19-20 FPS). Locked with that reason; `BISTRO_APPLE_SOLARI=1` turns it on for testing |

On the A18 Pro it runs with a defect that is open: only the sun lights the
scene. The lamps glow and light nothing, and a street in the shade is nearly
black, by day and at night, with every denoiser and without one; the same
build on Vulkan has lamp light and bounced light. It is in every picture
taken on the Mac since Solari first ran there (2026-12-06), and was missed
because the first view judged was a sunlit one. Auto exposure, translucency,
the clouds, glass, the probes, the dining room, the scene profile, the
upscaler and the metalness maps were each switched off in turn without
effect; what is left is in `bevy_solari` or wgpu's Metal backend and has not
been looked into.

Where it cannot run the Graphics menu has no Lighting row. With a selection made
with `BISTRO_LIGHTING` the picture is rasterised, and a line in the Graphics menu
gives the reason ("Solari not running: this GPU or graphics API lacks
arrays of buffers; wgpu has them on Vulkan").

Cost and quality: without a denoiser it is a demonstration, not a way to
play. The player's benchmark then runs at 10 FPS on the RX 6850M XT (96
rasterised), at 21 FPS on the RTX 3050 Ti (58 rasterised) and at 3 FPS on
the A18 Pro (23 rasterised), and the picture is grainy: TAA averages some
of the grain, and an upscaler makes it faster and visibly noisier, because
each traced pixel then covers four. With a denoiser and an upscaler the
picture is clean and the benchmark runs at about 40 FPS on both discrete
GPUs (SVGF with FSR 3.1 Quality on the RX 6850M XT, DLSS RR Performance on
the RTX 3050 Ti) and at 12 FPS on the A18 Pro (MetalFX Denoiser or SVGF, at
MetalFX Performance). Numbers are in `docs/solari-denoising.md` and the
performance baseline.

Optional scripted-startup overrides (the menus are the normal
interface):

| Variable | Effect |
| --- | --- |
| `BISTRO_CAMERA=0..6` | Select one of the named static cameras (5 Bar and 6 Dining room are inside the bistro) |
| `BISTRO_AO=vbao` / `cacao` / `hbao` / `off` / `cortao` | Override the starting AO technique (CORTAO; `gtao` is the legacy VBAO alias) |
| `BISTRO_UPSCALER=fsr1` / `fsr` / `fsr4` / `dlss` / `xess` / `metalfx` | Start with an upscaler enabled (`fsr` is FSR 3.1; `fsr1` is the cheap spatial FSR 1 with a small TAA in front; `metalfx` is Apple's temporal scaler, Metal only) |
| `BISTRO_QUALITY=native` / `balanced` / `performance` / `ultra` | Starting upscaler quality |
| `BISTRO_FRAMEGEN=1` | Start with frame generation enabled |
| `BISTRO_FRAMEGEN_DEBUG=only-generated` / `internals` | Show only generated frames (their artefacts become visible), or FSR's internals |
| `BISTRO_FRAMEGEN_PROTECT_UI=0` | Let frame generation move the UI with the picture (on by default), to see what UI protection does |
| `BISTRO_SUN=lux` | Override the directional-light illuminance |
| `BISTRO_DAY_NIGHT=1` | Start the sun/moon cycle immediately |
| `BISTRO_TIME_HOURS=22` | Start the cycle at a given hour (0–24) |
| `BISTRO_DAY_SPEED=x` | Hours per second while the day cycle runs (default 0.1: a 240-second day); `0` holds the clock |
| `BISTRO_NIGHT=1` | Start with the day/night swap: the sky goes to night as the demo starts |
| `BISTRO_CLOUDS=0` | Start without the clouds |
| `BISTRO_CLOUD_COVER=x` | Cloud cover, 0 (clear) to 1 (overcast); default 0.45 |
| `BISTRO_CLOUD_SHADE=1` | A cloud in front of the sun dims it, and the street's cubemap has the clouds (off by default; the menu's **Cloud shade** row does the same) |
| `BISTRO_CLOUD_STEPS=n` | Steps along each view ray through the clouds (default 28 at Cloud quality High, 16 at Low) |
| `BISTRO_LIGHTING=solari` | Start with Solari, the raytraced lighting (see Solari above) |
| `BISTRO_SOLARI_RESTIR=0` | Solari without ReSTIR: faster, far noisier without a denoiser (`1` turns it on where a denoiser's default is off) |
| `BISTRO_SOLARI_DENOISER=svgf` | Start Solari with a denoiser: `svgf`, `dlss-rr`, `metalfx-denoiser` (default `none`) |
| `BISTRO_PRESENT=vsync` | Fix how frames are presented: `vsync` (strict: a late frame waits for the next refresh), `relaxed` (a late frame is shown at once and tears), `immediate` (no vsync) or `mailbox`. Unset, the demo presents with strict vsync and a benchmark without. The Display menu's **VSync** row switches vsync on and off live; with it on, the mode is the one this variable picks. Until 2026-12-07 the default was Bevy's `AutoVsync`, which is `relaxed` where the driver offers it: on Vulkan a late frame went through, and every frame over 8.3 ms on a 120 Hz panel tore (RTX 4090, 4K, about 5% of frames on the tour) |
| `BISTRO_CORTAO_RADIUS`, `_SCREEN_RADIUS`, `_SLOPE`, `_BACKFACE_THRESHOLD`, `_BACKFACE_BOOST`, `_MIP_BIAS`, `_STRENGTH` | Set one of CORTAO's parameters at start (tuning runs) |
| `BISTRO_CORTAO_VIEW=ao` | Show CORTAO's occlusion buffer instead of the picture (`bent`: its bent normals) |
| `BISTRO_CORTAO_HALF=1` | CORTAO traces one pixel in four (the demo traces every pixel, as the reference does; the menu's **AO resolution** row does the same) |
| `BISTRO_CACAO_HALF=1` | CACAO runs at half resolution (the demo runs it at full resolution; the library's default is half; the menu's **AO resolution** row does the same) |
| `BISTRO_AO_REFERENCE=1` | Measuring tool: the ambient occlusion is ray-traced against the scene (needs ray queries and CORTAO as the AO technique; see "Ray-traced AO reference") |
| `BISTRO_SOLARI_REFERENCE=1` | Measuring tool: under Solari lighting (no upscaler) the picture is `bevy_solari`'s path tracer, averaged while nothing changes (needs ray queries; see "Path-traced Solari reference") |
| `BEVY_RENDER_TARGETS_LOCK=dlss,solari` | Render targets not to offer (read by `bevy_render_targets`, not by the demo; `--lock` does the same) |
| `BISTRO_AMBIENT=n` | Override `GlobalAmbientLight` brightness |
| `BISTRO_IBL_INTENSITY=n` | Override environment-light intensity |
| `BISTRO_FAKE_GI=1` | Enable the upstream fake-GI spot lights (off by default) |
| `BISTRO_FLAT_MATERIALS=1` | Use a uniform dielectric roughness (debug) |
| `BISTRO_NORMALS=0` | Turn normal maps off (`--no-normals` does the same) |
| `BISTRO_NO_ATMOSPHERE=1` | Use the static environment map instead of the built-in atmosphere |
| `BISTRO_NO_IBL=1` | Disable the environment-map / atmosphere IBL |
| `BISTRO_NO_SUN=1` | Disable the sun and moon lights |
| `BISTRO_SKYBOX=1` | Static-env fallback: render the environment cubemap as a skybox |
| `BISTRO_FULLSCREEN=1` | Borderless fullscreen on the primary monitor |
| `BISTRO_NO_INTERIOR=1` | Skip the interior wine-bar scene |
| `BISTRO_NO_BLOOM=1` | Disable bloom |
| `BISTRO_BLOOM=x` | Bloom intensity (default 0.04) |
| `BISTRO_AUTO_EXPOSURE=0` | Start with the fixed exposure (the menu's **Auto exposure** row does the same) |
| `BISTRO_AUTO_EXPOSURE_FLOOR=x` | What auto exposure brings a dark picture to, in stops below white (default -3.4) |
| `BISTRO_TRANSMISSION_STEPS=n` | Copies of the picture taken for what is seen through glass (default 1; 0 makes glass black) |
| `BISTRO_GLASS=0` | Glass keeps the scene's near-black base colour and casts shadows |
| `BISTRO_GLASS_REFLECTANCE=x` | How much window glass reflects (default 0.5, real glass; 0.2 without the street's cubemap, where a pane would mirror the sky map's horizon) |
| `BISTRO_STREET_PROBE=0` | No cubemap of the street: everything outdoors reflects the sky's environment map and is lit by it |
| `BISTRO_REFLECTION_RES=n` | Sharpness of the street's reflections, 25 to 100 percent (default 100): a cubemap face as many pixels across as the view is high, to the nearest power of two (2048 at 2160 lines, 1024 at 1080), at most 2048 (the menu's **Reflection resolution** slider does the same) |
| `BISTRO_INTERIOR_FIT=0` | Load the dining room file at its own scale (9% too small, the handling before 2026-12-06) |
| `BISTRO_INTERIOR_SHELL=1` | Keep the dining room file's own copy of the bistro's building |
| `BISTRO_DRINKS=0` | Wine, beer and ice stay alpha-blended, as in the scene (and are not drawn inside their glasses) |
| `BISTRO_LAMPS_BY_DAY=1` | The lamps stay on by day |
| `BISTRO_INTERIOR_PROBE=0` | No reflection probes in the dining room: it is lit by the sky |
| `BISTRO_CONTACT_SHADOWS=n` | Contact shadows: 0 none (the default since 2026-12-07, on every GPU), 1 the sun's (the discrete-GPU default until then), 2 the lamps' too (about a third of the frame rate on the RX 6850M XT). The Graphics menu's **Contact shadows** row does the same; with 0 the camera has no contact shadows at all and the row has no effect. Under an upscaler too: Bevy 0.20 marched them over the whole depth buffer while the view is drawn into a corner of it, and from 2026-12-07 until the march was corrected (`patches/README.md`, "`bevy_pbr` 0.20.1") they were off under an upscaler |
| `BISTRO_METALNESS_MAPS=0` | Materials are dielectric unless their name contains `metal` (the handling before 2026-12-06) |
| `BISTRO_FINISHES=0` | Roughness and metalness from the scene's constant Specular maps, not by kind of surface (see "Material handling") |
| `BISTRO_NO_TRANSMISSION=1` | Zero specular/diffuse transmission (skips the transmissive pass) |
| `BISTRO_TRANSLUCENCY=1` | Leaves, plants and curtains let light through (off by default; the menu's **Translucency** row does the same) |
| `BISTRO_LAMP_GLASS=0` | Lamp glass keeps the scene's black base colour (see "Sky, day/night, and moon") |
| `BISTRO_NO_PRACTICAL_LIGHTS=1` | Skip the street-lamp / sign / interior point lights |
| `BISTRO_LIGHT_RANGE_SCALE=x` | Scale every practical light's range (clustered-light cost) |
| `BISTRO_SUN_SHADOWS=0` | Sun/moon without shadow maps |
| `BISTRO_SHADOW_FILTER=hw2x2` / `temporal` | Shadow filtering method (default Gaussian) |
| `BISTRO_CASCADES=n`, `BISTRO_SHADOW_DISTANCE=m` | Cascade count and maximum shadow distance |
| `BISTRO_SHADOW_MAP_SIZE=n` | Directional shadow-map resolution (default 2048 at Shadow quality High, 1024 at Low) |
| `BISTRO_ANISOTROPY=n` | Anisotropic filtering for all textures (default off: glTF filters). Images without a sampler of their own (the reflection maps filtered from the street's cubemap) are trilinear either way; before 2026-12-07 the demo made them nearest, which gave the blocks in window glass hard edges (the blocks themselves were the magnification in "What the street reflects") |
| `BISTRO_PROFILE=full` / `igpu` | The GPU class the Graphics menu's shadow, lamp and cloud values start from; `igpu` is picked automatically on integrated GPUs (see below) |
| `BISTRO_FPS_LIMIT=n` | Start with an FPS limit of `n` (the Display menu's **FPS limit** row does the same; lifted during a benchmark) |
| `BISTRO_MENU=graphics` | Open a menu at the start (`general`, `level`, `graphics`, `display`, `debug`), for screenshots |
| `BISTRO_DIRECT_DRAWING=0` / `1` | Draw meshes directly instead of with indirect, GPU-culled draws. On by default on Intel GPUs with DX12 only (see below) |
| `BISTRO_OCCLUSION_CULLING=1` | Bevy two-phase GPU occlusion culling for the camera and sun cascades (no gain measured on Iris Xe) |
| `BISTRO_PRESENT=immediate` / `mailbox` / `relaxed` | Present mode (default strict vsync; see above) |
| `BISTRO_PLAN=plan.toml` | Run a capture plan in this launch: set cameras, upscalers, qualities, AO, lighting and denoisers live, let each settle, measure frames, save a screenshot and a JSON line per capture, exit. `BISTRO_PLAN_OUT=file.jsonl` moves the output (default next to the plan). See [`capture-plan.md`](capture-plan.md) |
| `BISTRO_DEV_API=1` / `<port>` | Development: drive this one running demo from outside (set settings, read what runs, settle, screenshot, measure) over the Bevy Remote Protocol on 127.0.0.1 (`1` is port 15702), without relaunching it per test. Needs a build with `--features dev-api`; `scripts/dev-api.py` is the client. See [`dev-api.md`](dev-api.md) |
| `BISTRO_DETERMINISTIC=1` | Determinism mode, for screenshots that compare between runs and machines: day clock and tour stopped, clouds frozen, auto exposure off unless `BISTRO_AUTO_EXPOSURE=1`, camera static (a plan's `deterministic = true` does the same; see [`capture-plan.md`](capture-plan.md)) |
| `BISTRO_MENU_FUZZ=<frames>[,<seed>][,<Row>\|<Row>...][,immediate]` | Development aid: presses a random arrow of the settings menu every `<frames>` frames once the scene is ready (as a click does), and logs each press; rows named as logged (`Upscaler\|Lighting`) limit it to those. By default it uses the menu as a player does: heavy presses are staged and it presses Apply every 1 to 4 presses (Revert when the set does not fit), and answers a display confirmation with Keep or Revert. `immediate` makes every change at once, without Apply or confirmation, to stress the renderer with one rebuild per press (e.g. `BISTRO_MENU_FUZZ=30,1,Upscaler\|UpscalerQuality,immediate`). A fuzz run neither reads nor writes the settings file |
| `BISTRO_SETTINGS_FILE=<path>` / `off` | Use another settings file, or none (see "Applying settings") |
| `BISTRO_NO_SAFE_MODE=1` | Never start in safe mode, and write no session marker (automation) |
| `BISTRO_CAMERA_POS=x,y,z` + `BISTRO_CAMERA_LOOK_AT=x,y,z` | Place the start camera exactly (scripted captures). The performance HUD shows both for the current view (`POS`, `LOOK`), with its yaw and pitch and the sun's azimuth and elevation (`BISTRO_SUN_AZIMUTH`, `BISTRO_SUN_ELEVATION`), so a screenshot with the HUD is enough to stand in the same place under the same sun |

### The player's benchmark

`--benchmark`, the launcher's Benchmark button, or Esc > Run benchmark.

- Flies one loop of the camera tour (below) after a 5 s warm-up, with the
  settings as they are. A line at the top counts down; Esc cancels.
- `--benchmark` (and the launcher's button) starts from the defaults and the
  `BISTRO_*` variables, not the settings file, so that its number does not
  depend on what was last chosen in the menus; nothing is saved in that run.
  Esc > Run benchmark measures what is applied at the time, and nothing is
  saved while it runs.
- Vsync is off while it runs and comes back after (the JSON line's
  `present` field says what was used). With vsync the number depends on the
  display: a late frame waits for the next refresh. Before 2026-12-07 the
  demo's vsync let a late frame through on Vulkan and held it on Direct3D 12,
  which cost the RX 6850M XT 17% of its average on a 120 Hz panel.
  `BISTRO_PRESENT` fixes the mode instead.
- It does not exit. The Esc menu opens with the result: average and 1% low
  frame rate (the slowest 1% of frames), frames and seconds, the frame rate
  shown when frame generation is on, GPU and API, window size, AO, upscaler.
- The same JSON line as the scripted bench (with `"started_by":"player"`) is
  appended to `benchmark.jsonl` in the screenshot folder (see F12 below),
  with a screenshot `benchmark-<time>.png` beside it.

### Scripted benchmark mode

Used by `scripts/bench_bistro.ps1` / `bench_matrix.ps1`:

| Variable | Effect |
| --- | --- |
| `BISTRO_BENCH_SECONDS=n` | Measure `n` seconds once the scene is ready to render (see "Loading screen") and the warm-up is over, write one JSON line, exit. A scene not ready within `BISTRO_READY_TIMEOUT` exits 3 with what was pending, and writes no line |
| `BISTRO_BENCH_WARMUP=n` | Warm-up seconds before measuring, counted from the handoff (default 12) |
| `BISTRO_READY_TIMEOUT=n` | Seconds the loading screen waits for the scene to be ready to render (default 120); see "Loading screen" |
| `BISTRO_BENCH_FRAMES=1` | Adds every measured frame time to the line (`frame_ms`), for stutter |
| `BISTRO_BENCH_OUT=path` | JSONL output (default `bistro_bench.jsonl`) |
| `BISTRO_BENCH_LABEL=text` | Cell label copied into the line |
| `BISTRO_BENCH_SWITCH_LIGHTING=n` | Switch to the other lighting (Raster or Solari) `n` seconds after the scene is ready: the `L` key, for a run without a keyboard. The line's `lighting_running` says what lit the measured frames, and `lighting_unavailable` why Solari did not where it was asked for (as `solari_denoiser_unavailable` for the denoiser) |
| `BISTRO_GPU_TIMINGS=1` | Add Bevy's per-pass GPU timestamps (`gpu_ms`) to the line. Not available on Apple GPUs (no timestamps inside passes) |
| `BISTRO_BENCH_SCREENSHOT=path` / `0` | Where the end-of-run screenshot goes (default `<label>.png` next to the output), or `0` for none |
| `BISTRO_BENCH_MOTION=pan` | Sway the camera ±8° around its spot (5 s period) while warming up and measuring, to see how motion vectors are used |
| `BISTRO_BENCH_MOTION=cut` / `cut-noreset` | After measuring, jump to the next static camera and take the screenshot 2 frames later, with or without resetting TAA/upscaler history |
| `BISTRO_BENCH_MOTION=tour` | Measure one loop of the camera tour (below); `BISTRO_BENCH_SECONDS` is optional and ignored |
| `BISTRO_TOUR_SHOTS=n` | With `tour`: also save `n` screenshots evenly along the loop as `<label>-tour-NN.png` (they cost frames; leave off for timing) |

With frame generation on, the bench line also gets `framegen_rendered` and
`framegen_generated`: the frames rendered and generated while measuring.
In-engine screenshots show rendered frames. To see generated ones, use
`BISTRO_FRAMEGEN_DEBUG=only-generated` and capture the desktop
(`scripts/capture_screen.ps1`).

Camera tour (T in the demo, `BISTRO_TOUR=1` from the start, or the bench's
`tour` motion): a loop through the five capture points, about 54 s.

- All at street level: from the Bookshop up the main street and across the
  plaza to the Courtyard, short hops to the Archway, Le Paris Club and the
  Terrace, then a fast flight down the main street back to the Bookshop.
- At each point the camera holds 4 s and pans from the side it arrived on
  toward the side it leaves by. In flight it looks ahead along its path and
  turns to the next view as it slows down.
- The sky runs `BISTRO_TOUR_DAYS` full days a loop (default 3) from
  `BISTRO_TIME_HOURS` (default 10:00). The clock slows to a quarter around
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

`F12` saves a screenshot at any time, outside benchmark mode too: to
`BISTRO_SCREENSHOT_DIR`, else `screenshots/` in the working directory
(`~/Pictures/Bistro` when the game runs from a macOS application bundle), else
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
cargo build -p bistro_demo --release --features full,trace --target-dir target/trace
powershell -ExecutionPolicy Bypass -File scripts\bench_bistro.ps1 -Adapter AMD -Backend dx12 -Seconds 3 -Warmup 6 -Exe target\trace\release\bistro_demo.exe -Env @{ RUST_LOG = "info,wgpu=info,wgpu_core=info,wgpu_hal=info" }
```

`gpu_total_ms` is the sum of the timed passes. CORTAO, CACAO, HBAO and FSR 3.1
have their own spans (`cortao`, `cacao`, `hbao`, `fsr3_upscale`). DLSS, FSR 4 and
XeSS run on their own command lists and are not timed.

## Loading screen

The demo starts behind an opaque loading screen (the project's name, a bar,
and each condition with how far it is) and hands off to the scene only when
it is ready to look right. The scene renders underneath all along: that is
what compiles its pipelines, draws its shadow maps and takes the street's
cubemaps. The readiness is `bevy_render_targets::RenderReadiness`
(`crates/bevy_render_targets/src/readiness.rs`), usable by any app; the
screen and the demo's own conditions are `crates/bistro_demo/src/loading.rs`.

| Condition | Met when | Bevy 0.20 API |
| --- | --- | --- |
| `assets` | The glTF files (and the environment maps without the atmosphere) and everything they depend on are loaded. A failed file is listed and not waited for | `AssetServer::get_recursive_dependency_load_state` on each `Handle<Gltf>` (its `#Scene0` does not list the textures) |
| `uploads` | Every texture, mesh and `StandardMaterial` extracted to the render world has its GPU version, including those Bevy deferred to later frames (upload budget, a material waiting for its textures) | `ExtractedAssets<A>` before and `RenderAssets<A>` / `ErasedRenderAssets` after `prepare_assets::<A>`, in the render world, reported to the main world |
| `pipelines` | No pipeline is queued or compiling. A pipeline that failed is counted, not waited for | `PipelineCache::waiting_pipelines` and `pipelines()`, after the queue is processed (`RenderSystems::Cleanup`) |
| `scene` | Every glTF scene is instanced and the lamps' lights are placed | `WorldInstanceReady` (bench.rs `SceneReady`) |
| `reflections` | The street's cubemap has been taken and filtered twice (not with Solari, nor without the street probe) | `street_probe::Capture::settled`, the same signal a plan's settle waits for |
| `raytraced_scene` | Under Solari: no mesh is left to convert for ray tracing | `SolariSceneProgress` |

When all hold, 10 more frames must pass with every condition still met, no
new texture, mesh or material uploaded (one that changes and is prepared
again, such as a lamp material at dusk, does not count) and no pipeline
added. Shadow maps have no signal of their own: they are drawn every frame once their pipelines exist, so
"pipelines compiled, then 10 frames" covers them. The overlay then fades out
(0.4 s) and one line is logged, of this form (the times are made up, not
measured):

```
render ready after 21.4 s (assets 6.2 s, uploads 9.8 s, scene 10.1 s, pipelines 14.6 s, reflections 21.2 s; then 10 stable frames)
```

Each time is when that condition was last met (a condition can be met, then
unmet again by a later stage: uploads go pending again when the scene's
materials are fixed at instancing). If the scene is not ready within
`BISTRO_READY_TIMEOUT` seconds (120 by default), the screen says what is
still pending for 5 s and shows the scene anyway, and the log has
`render not ready after 120.0 s, still pending: ...`. A capture plan and a
scripted benchmark stop there with exit code 3 and that list instead: their
pictures and timings never include the loading screen or a scene still
loading. A plan's `warmup_seconds` and `BISTRO_BENCH_WARMUP` count from the
handoff.

## Assets

The Bistro assets are **part of the project**, in `assets/bistro/` and
`assets/environment_maps/` (1.9 GB; under git they are Git LFS objects).
They are the ORCA scene, CC BY 4.0, in the glTF conversion
by qian-o with the changes listed below; the licence asks for those changes
to be stated, which `assets/bistro/ATTRIBUTION.md` does. Nothing has to be
downloaded or prepared to build and run.

The script that made them is kept, to make them again from upstream after a
change to the preparation:

```powershell
# Downloads qian-o/GLTF-Assets and DGriffin91/bevy_bistro_scene with Git LFS,
# copies the exterior + interior wine scenes, KTX2 textures, prefiltered
# environment maps, and the upstream fake-GI light glTF, then rewrites the
# glTF for Bevy 0.20.
powershell -ExecutionPolicy Bypass -File scripts/fetch_bistro.ps1
```

The preparation script:

1. Removes the `KHR_texture_basisu` extension syntax. The textures already have
   a core `source`, and Bevy 0.20 loads the KTX2 images through its ktx2 +
   basis-universal image loader.
2. Moves the packed `Specular` map (R=occlusion, G=roughness, B=metalness) from
   the `KHR_materials_specular` slot to
   `pbrMetallicRoughness.metallicRoughnessTexture`.
3. Replaces sub-4x4 KTX2 normal maps (all 1x1 placeholders) with 1x1 PNGs.
   wgpu rejects BC7 textures whose base dimensions are not multiples of 4.
4. Keeps a `.original` glTF backup (git-ignored, like the `Textures.nomips`
   backup of the next step). `ATTRIBUTION.md` is a committed file: after a
   change to these steps, change it too.
5. Runs `bistro_texprep` (below) to give every texture a full mip chain.

### Scene textures live on the GPU only

The scene's textures are 1.75 GB of BC7 (`assets/bistro/Textures`, with their mip
chains). Bevy's glTF loader keeps a copy of every texture in the main world
by default (`GltfLoaderSettings::load_materials` is
`RenderAssetUsages::default()`, both worlds, and the loader hands it to each
texture as its `asset_usage`), so the demo held those 1.75 GB twice: once in
VRAM and once in ordinary memory. On a GPU that shares its memory with the
CPU (Apple silicon, AMD APUs, Intel integrated graphics) both copies come out
of the same pool, so the copy cost as much graphics memory as the textures
themselves.

The demo loads the three glTF files with `load_materials =
RenderAssetUsages::RENDER_WORLD` (`gpu_only_textures` in `main.rs`): Bevy
uploads each texture and drops its pixels from the main world, which keeps
only the image's size and format. Nothing reads scene texels on the CPU:

- The material fixes at load (`fix_scene_materials`, `stage_lamps`,
  `stage_translucency`) change `StandardMaterial` parameters and texture
  handles, never images. A changed material is prepared again from the
  textures already in the render world; no texture is uploaded again.
- Solari reads meshes on the CPU, not textures. The only `Assets<Image>`
  users in the workspace (`clouds.rs`, `street_probe.rs`,
  `spawn_interior_probe`, Bevy's `GeneratedEnvironmentMapLight` for the
  street cubemap) work on images of their own, or read only an image's size.
- The prefiltered environment maps (`BISTRO_NO_ATMOSPHERE=1`) are loaded the
  same way (`ImageLoaderSettings::asset_usage`): only the GPU reads them.

The meshes keep their main-world copy (`load_meshes` stays at both worlds,
~241 MB): Solari reads them on the CPU and rewrites their vertex layout
(`make_mesh_raytraceable`).

A texture without a main-world copy cannot be uploaded again. Bevy's
renderer recovery (`RenderErrorPolicy::Recover`, which re-extracts every
asset after a lost device) would lose the scene's textures; the demo does not
use it (a lost device ends the run).

### Texture mip chains (`bistro_texprep`)

The qian-o KTX2 textures are UASTC with **only mip level 0**. Without mips,
distant surfaces sample a full-resolution texture per pixel: high-frequency
detail aliases into shimmer, and emissive dot textures (the green pharmacy
cross is an LED-dot matrix) turn into hundreds of flickering points across the
square. It also costs bandwidth on every GPU, most visibly on integrated ones.

`crates/bistro_texprep` transcodes each single-level UASTC texture to BC7 with
a full mip chain (sRGB-correct downsampling per the file's transfer function)
and rewrites the KTX2. It is idempotent (textures that already have mips are
skipped) and keeps the originals in `assets/bistro/Textures.nomips`.

It also completes the normal maps. The `*_Normal.ktx2` files hold X and Y
only: blue is 0 in every texel. A renderer that reads three channels, as Bevy
does for BC7, takes that for a normal pointing into the surface, which is why
the scene used to look lit from below with normal maps on. The tool rebuilds
blue as `sqrt(1 - x² - y²)` and encodes level 0 again for these files.

```powershell
cargo run -p bistro_texprep --release -- assets/bistro/Textures
```

`--redo-normals` converts the normal maps again from their originals in
`Textures.nomips`, for textures processed before the tool completed them:

```powershell
cargo run -p bistro_texprep --release -- --redo-normals assets/bistro/Textures
```

On the Iris Xe this alone moved the Vulkan baseline from ~14.5 to ~16 FPS.

### Integrated-GPU profile

On an integrated GPU (or with `BISTRO_PROFILE=igpu`) the demo starts with
Shadow quality Low (2 cascades at 1024², a 60 m shadow distance), Lamp light
range Half and Cloud quality Low. Contact shadows start off on every GPU (6% of
the frame rate on the Iris Xe when on). On the Iris Xe these values took the
frame rate from 16.3 to 22.3 FPS (Vulkan, 1920x1200), measured when contact
shadows were still on for discrete GPUs. `BISTRO_PROFILE=full` starts with
the discrete-GPU values; individual `BISTRO_*` knobs always win. The Graphics
menu changes each value live (see "Shadows and detail" above).

### Direct drawing on Intel DX12

On an Intel GPU with DirectX 12 the camera gets Bevy's `NoIndirectDrawing`:
meshes are drawn with plain draw calls instead of indirect, GPU-culled ones.
`BISTRO_DIRECT_DRAWING=0` or `1` overrides the choice on any GPU.

Bevy needs the first instance of an indirect draw in the shader, which on
DX12 takes a command signature that also sets root constants. Intel's driver
needs about 0.1 ms for each such call. Opaque meshes go out in a few
multi-draws, but every glass and transparent mesh is a call of its own, so
the glass pass alone took 8 ms on the Iris Xe (1 ms on Vulkan).

| Iris Xe, 1920x1200, no upscaler | Indirect | Direct |
| --- | ---: | ---: |
| DX12, glass pass (GPU) | 8.0 ms | 1.4 ms |
| DX12, no AO | 15.8 FPS | 21.1 FPS |
| DX12, VBAO | 14.2 FPS | 18.3 FPS |
| Vulkan, no AO | 22.6 FPS | 23.5 FPS |

Direct drawing costs CPU time (recording 6.5 -> 10.6 ms on the Iris Xe,
5.4 -> 8.0 ms on the RX 6850M XT) and gives up GPU culling, so it stays off
where the GPU is not the limit. The RX 6850M XT pays 0.35 ms a frame for the
same indirect calls on DX12 and keeps them. It is off with
`BISTRO_OCCLUSION_CULLING=1`, which needs indirect draws.

A game on Bevy 0.20 can do the same: insert
`bevy::render::view::NoIndirectDrawing` on the camera when the adapter is
Intel's (`RenderAdapterInfo::vendor == 0x8086`) and the backend is DX12.

## Material handling

At scene instancing, `fix_scene_materials`:

- **flips the normal maps' green channel**: they are DirectX-style (green
  points down the image), and glTF expects it to point up. The mesh tangents
  follow glTF. `BISTRO_NORMALS=0` or `--no-normals` turns normal maps off.
- gives each material a roughness and metalness of its kind (`finish` in
  `main.rs`, since 2026-12-07). The scene's packed Specular maps (R
  occlusion, G roughness, B metalness) are 16x16 constants for all but the
  Vespa, the bistro's main door and a traffic sign: occlusion 0, roughness
  0.74 (188/255), metalness 0 or 1. Stone, wood, paint, cloth, the cobbles
  the scene calls wet and chrome all had one roughness, the bronze fittings
  were mirrors (roughness 0), and the occlusion channel holds nothing (it is
  not used). The table gives typical values for each kind of surface: stone
  and render 0.85, cloth 0.9, leaves 0.55, gloss paint 0.45, worn varnish
  0.45, cement floor tiles 0.55, wet cobbles 0.4, china 0.15, chrome 0.15 to
  0.22. Materials marked metal whose base colour is darker than any bare
  metal (`Banner_Metal` sRGB 14, `Streetlight_Metal` 82,
  `MASTER_Black_Metal` 123; a metal's base colour is its reflectance, at
  least about half the light) are painted or blackened iron, dielectric at
  0.5: as metals they were dark mirrors of the street. The three real maps
  are kept. `BISTRO_FINISHES=0` uses the scene's values;
  `BISTRO_FLAT_MATERIALS=1` falls back to a uniform dielectric roughness for
  debugging. The values are typical, not the scene's lost ones, and are in
  testing against the published renderings.
- takes metalness from the scene's metallic/roughness maps where `finish`
  leaves a material alone (every material has a metallic factor of 1 and a
  map that says where the metal is): the Vespa's chrome, its mirror and the
  door handles are metal. Until 2026-12-06 everything was dielectric unless
  the material name contained `metal`; `BISTRO_METALNESS_MAPS=0` is that
  handling,
- makes window glass clear and keeps it out of the shadow maps (see "Glass
  and the room behind it"),
- lights the bulbs of the string lights and not their wire (`Stringlights`
  is the wire; the materials with `Emissive` in the name are the bulbs, and
  their emissive map has each bulb's colour),
- enables double-sided alpha-mask materials and transmitted shadow receivers,
- with translucency on (off by default), lets light through leaves, plants
  and curtains (diffuse transmission 0.6, the value of Bevy's own Bistro
  example), so a hedge or a tree with the sun behind it is lit and not a dark
  mass. The forged iron and the lettering are cut-outs too and stay opaque.
  Each light is worked out a second time for the far side of these surfaces;
  the **Translucency** row switches it. It is off by default because the
  leaves' brightness does not hold steady across the AO techniques and
  lighting conditions (`remaining-work.md`, "Foliage translucency"),
- gives lamp glass a white base colour in place of the scene's black one
  (see "Sky, day/night, and moon"),
- keeps the interior's practical lights and removes only authoring cameras.

Tiny normal maps are flat; other KTX2 textures stay BC7 compressed.

### Glass and the room behind it

The bistro's dining room is a second scene file behind the windows and the
door. Until 2026-12-06 it could not be seen from the street, for two reasons:

- Bevy draws what is behind a transmissive surface from a copy of the
  picture, and `ScreenSpaceTransmission::steps` says how many such copies
  it takes. With 0 (the value in Bevy's own Bistro example, whose scene file
  has no transmissive glass) there is no copy and every pane is black. The
  demo takes 1 (`BISTRO_TRANSMISSION_STEPS`).
- The scene gives its glass a near-black base colour, and Bevy multiplies
  what is seen through a transmissive surface by that colour. Window glass
  now has a plain base colour of 0.92 and no base-colour texture; wine
  bottles keep theirs. Glass casts no shadow. `BISTRO_GLASS=0` keeps the
  scene's own glass.
- What a pane reflected was the sky's environment map, which knows nothing
  of the houses across the street: seen at an angle a window was a mirror of
  the horizon and hid the room behind it. Glass is non-metal, and it now
  reflects the street (next section) at the `reflectance` of real glass, 0.5.
  Without the street's cubemap it is 0.2, which fades the reflection out
  (Bevy does that below 0.5). `BISTRO_GLASS_REFLECTANCE=x` sets it.
- Wine, beer and ice are alpha-blended in the scene and sit inside glasses.
  Bevy draws blended surfaces after glass, and glass has written its depth
  by then, so every glass on the tables was empty. They are opaque here
  (`BISTRO_DRINKS=0` undoes it); water stays blended. Their index of
  refraction (1.33 in the scene's notes, 1.55 for the glass) is not
  simulated: Bevy's refraction needs a thickness these meshes do not have.

### One bistro, not two

The dining room's scene file has the bistro's building in it a second time:
its doors, door and window frames, the panelling of both fronts and the
walls above (55 pieces), for a rendering of the room on its own. The two
files were made at one scale and in one place: at the street's scale 54 of
the 55 pieces lie on the street file's to the centimetre. The converted
files do not load that way. The street's root node has a scale of 0.016 and
the room's 0.01461 with a small shift, so until 2026-12-06 the room was 9%
too small, with gaps between its walls and the building, and its copy of the
building stood 0.2 to 0.7 m behind the real one: two doors one behind the
other, and a second set of frames seen through every window.

The demo now loads the room at the street's scale and takes its copy of the
building out; the street file's building is the one that is drawn, from
outside and from inside. `BISTRO_INTERIOR_FIT=0` and
`BISTRO_INTERIOR_SHELL=1` are the earlier handling.

### What the street reflects

The sky's environment map has no houses in it. Everything glossy outdoors
(glass, the scooter, the lamps' globes) reflected the
horizon where a house front should be, by day and at night, and a wall in
the shade was lit by a sky it cannot see.

The demo now takes a cubemap of the scene from the square in front of the
bistro's door (256 pixels a face, at 3 m) and gives it to everything outside
the bistro as its surroundings: three reflection probes whose boxes end on
the bistro's two fronts and its door, with the cubemap filtered at run time
by Bevy's `GeneratedEnvironmentMapLight`. A pane shows the houses opposite
and the sky above the roofs; a wall in the shade gets the light the sunlit
paving throws back (warm, where the sky's fill was blue); at night the
street has the lamp-lit fronts around it and not the night sky's blue.

- It is one cubemap for the whole outdoors, without parallax correction: a
  reflection is right in direction and only roughly right in place, and a
  street far from the square has the square's surroundings.
- Until 2026-12-07 Bevy turned each reflected ray by its probe's box, size
  included, and the box in front of the door is 160 by 72 by 3.8 m: the door
  glass magnified the street about tenfold, and the leaves of the trees
  opposite came out as blocks 10 to 15 pixels wide at 4K at any reflection
  resolution. The ray now keeps its world direction (`patches/README.md`,
  "`bevy_pbr` 0.20.1"); the walls near the door are lit from the right
  directions too, and are a little darker for it.
- Its faces follow the view: as many pixels across as the view is high, to
  the nearest power of two (2048 at 2160 lines, 1024 at 1080), which the
  Graphics menu's **Reflection resolution** slider and `BISTRO_REFLECTION_RES` scale
  from 25 to 100 percent (default 100). They were a fixed 256 until
  2026-12-07, and glass showed the street in blocks. A new size takes a new
  cubemap, the way the first one is taken (a warm-up of three seconds, then
  the twelve faces of two cubemaps), and the street keeps its reflections
  until it is whole. At 2048 a face is drawn at about the cost of a
  1440p frame, and the cubemap with its filtered copy takes about 200 MB of
  GPU memory.
- Under an upscaler, Bevy 0.20 read the depth behind glass at the wrong
  place and showed this cubemap instead of the room behind the pane, blurred
  frosted glass over too wide a share of the picture, and marched contact
  shadows over the wrong part of the depth buffer (`patches/README.md`,
  "`bevy_pbr` 0.20.1"). Measured against TAA at 4K over 27 views (inside and
  out, by day, at dusk and at night), DLSS, FSR 3.1 and FSR 1 at Quality
  differ in 0.08% to 0.82% of pixels by more than 20 levels, at edges, in
  foliage and on the smallest lights.
- The sun's and the moon's discs are covered in the capture. They are the
  light the scene already has from its directional lights, and the sun's
  disc is too bright for the picture's format: with it the filtered cubemap
  was speckle.
- The covers do not hide the sun's reflections: in window glass, metal and
  the scooter's paint the sun was a thousand times brighter than any lit
  surface. Until 2026-12-07 those few texels went into the filter as they
  were. They came back as hot spots that every bumpy surface picked up as
  glints, in the shade as much as in the sun, since an environment light
  knows no shadows. The whole street looked metallic (the scooter, door
  frames, kerbs, cobbles). As the camera jitter moved the normal maps under
  the glints, they jumped every frame. Sun shadows did not cause it; they
  only darkened what the glints sat on, which is why switching them off
  hid it, and why Solari, which does not use the cubemap, had none.
  Each face is now copied into the cubemap with its texels held under 16 in
  the capture's own units (a sunlit white wall is about 1; colour kept).
  Measured still at 4K in the Archway view under TAA (RTX 4090), the mean
  frame-to-frame change of the picture fell from 0.24 to 0.08 (0-255
  luminance), and on the upper windows from 1.16 to 0.07. That is the same
  as with no cubemap at all. Ceilings of 4 and 64 give the same picture
  brightness: everything the street really reflects is under 4. With the
  hot spots gone, the street is darker than before at a fixed exposure
  (about 30%). That light was the sun counted a second time.
- The cubemap is used as it was taken where the sky light is at its default
  strength (the sky light is turned down to 0.35 because nothing shades it;
  the cubemap has the houses' shade in it). The Level menu's IBL slider moves
  both. With the lamps on it counts for 0.35: the square is the best-lit
  place in the scene, and the lamps are in the picture next to what they
  light.
- It is taken twice while the demo starts (the second has the first one's
  light in it) and again when the light has changed: the sun has turned 15
  degrees (4 when it is low), the lamps have come on or gone off, the
  exposure was set by hand. In between it is dimmed and brightened with the
  sun's height. A face costs the frame it is drawn in about as much again
  (the sun's shadow maps are drawn for that view too: 14 to 30 ms on the RX
  6850M XT), so later cubemaps are taken a face at a time with seven frames
  between, at most one cubemap in two seconds. With a steady light it costs
  nothing; with the day cycle running the average frame rate is 3% lower
  (71 against 74 FPS) and the 1% low is 48 against 64; through dusk, the
  worst case, 60 against 64.
- Under Solari it is not taken: the rays find the houses themselves.

`BISTRO_STREET_PROBE=0` leaves it out.

The room itself needed two more things:

- **Its own surroundings.** Sky light has no shadows, so the closed room was
  filled with blue light and its glossy surfaces reflected the sky. Three
  reflection probes (`LightProbe` with `EnvironmentMapLight::solid_color`)
  cover the room with an even warm white: 120 cd/m2 by day, 6 at night,
  following the sun. A probe is a box and the room is not (its two street
  fronts are 95 degrees apart and the door cuts the corner), so there are
  three boxes: one ending inside each front's wall, and one behind the door,
  turned to it and ending just inside it. `BISTRO_INTERIOR_PROBE=0` leaves
  them out.
- **An exposure that follows the picture.** By day the room is about 100
  times darker than the street. The **Auto exposure** row (on by default)
  puts Bevy's `AutoExposure` on the camera: it measures the picture and
  corrects it towards a target that depends on how bright the picture was (a
  floor for dark pictures; a brighter picture keeps a third of what it has
  over the floor, so a sunlit square stays brighter than a shaded street).
  The exposure the day/night cycle or the slider sets is where the
  measurement starts. It also makes the day street about as bright as in
  Bevy's published pictures, which the fixed EV100 13.5 was nearly two stops
  under. `BISTRO_AUTO_EXPOSURE=0` starts without it.

Bloom is 0.04 since then (it was 0.12; Bevy's example has 0.02). Lamp
emission is not scaled by the exposure, so with auto exposure raising a dark
picture, 0.12 laid a haze over the whole room.

### Compared with published renderings (2026-12-06)

Checked against Bevy's own Bistro example (`examples/large_scenes/bistro`,
0.19 and 0.20), the pictures in Bevy's 0.18 and 0.19 release notes, and the
scene's readme (ORCA, Amazon Lumberyard Bistro):

| Item | Reference | Here |
| --- | --- | --- |
| Normal maps | DirectX convention, two channels | Green flipped, blue rebuilt by `bistro_texprep`: same |
| "Specular" texture | Green roughness, blue metalness; red is occlusion and 0 in constant maps, so it must not be used as AO | Used as roughness/metalness only; no occlusion texture: same |
| Cut-out materials | Double-sided, diffuse transmission 0.6, thickness 0.2 | Same for leaves, plants and curtains since 2026-12-06 (was 0); forged iron and lettering opaque |
| Opaque materials | Back faces culled | Same |
| Sun | 20,000 lux, warm white, 3 cascades, at the default exposure (EV100 9.7), with contact shadows | The same direction. 100,000 lux through Bevy's atmosphere at EV100 13.5, which comes out nearly two stops darker than the reference; auto exposure makes up for it (below). The sun's contact shadows are off by default since 2026-12-07 (the Graphics menu's **Contact shadows** row; 5% of the frame rate when on) |
| Lamp glass, unlit | Black base colour in the source; the references show the lamps lit | White glass (above); the lamps are off by day since 2026-12-06 |
| Bloom | 0.02 in Bevy's example | 0.04 since 2026-12-06 (was 0.12): the lamps keep their glow, and the haze 0.12 laid over the picture under auto exposure is gone |
| Glass | Bevy's example loads a scene file whose glass is not transmissive, with no screen-space transmission steps; other engines' renderings show the shop displays and the dining room through the glass | Clear transmissive glass with one transmission step: the shop displays and the dining room are visible, by day and at night. Glass reflects the street (a cubemap taken from the square), at the reflectance of real glass |
| Metalness | From the metallic/roughness maps | Same since 2026-12-06 |
| Exposure | Fixed, bright (the sunlit street is near white) | Auto exposure, on by default; fixed EV100 13.5 by day and 6 at night without it |
| Dining room | Not in Bevy's example (exterior only) | Loaded at the street's scale, without its second copy of the building, with its own reflection probes |
| Reflections outdoors | The static environment map | A cubemap of the scene taken from the square, retaken as the light changes |
| Ambient light | Static environment map at 600 | Bevy's atmosphere drives sky light, so it follows the time of day |

Open: reflections outdoors come from one cubemap, so they are not right in
place (Bevy's screen-space reflections need deferred rendering and do not
apply to transmissive surfaces); refraction in the interior's liquids and
glasses; blended surfaces behind glass are not drawn (Bevy issue 8742: the
drinks are opaque for that reason, water in a glass is still missing); and
lamp emission, which is a fixed screen brightness: auto exposure brightens
the lamps with the rest of a dark picture.

### Lighting fixes (why the earlier shots looked bottom-lit and blown out)

There were three independent causes:

1. **The fake-GI spot lights point upward.** `BistroExteriorFakeGI.gltf`
   contains seven spot lights whose rotations are about 90 degrees around X
   (for example `q = [0.7071, 0, 0, 0.7071]`). In glTF and Bevy, a spot light
   shines along local `-Z`, so those lights shine straight up. They were on by
   default at 15% strength, adding light to the undersides of awnings, tables,
   plants, and facades. They are now **off by default**; `BISTRO_FAKE_GI=1`
   enables them scaled to 15% for comparison with the upstream demo.
2. **The sun was 5x too bright.** The demo used `100_000` lux
   (`DIRECT_SUNLIGHT`). The upstream Bistro demo uses `FULL_DAYLIGHT`
   (`20_000` lux) with the same exposure (EV100 9.7). At 100k lux the pavement,
   pots, and foliage clipped to white. The sun is now 20,000 lux
   (`BISTRO_SUN` overrides it).
3. **The normal maps had no blue channel.** They store X and Y only, and
   were read as three-channel normals with Z = -1: every normal pointed into
   its surface, so facades went dark and props blew out. `bistro_texprep` now
   rebuilds blue (see "Texture mip chains"), and normal maps are on by
   default. Flipping green or regenerating tangents could not fix this, which
   is why earlier attempts failed.

The directional light itself was always correct: its rotation puts its forward
vector at about `(0.40, -0.82, -0.42)`, i.e. downward. With the three fixes
above, the default view is lit from the upper left, shadows fall away from the
sun, pavement keeps its detail, and the interior is visible through the windows.

Ambient is 0 for the atmosphere path (the atmosphere IBL provides the fill),
with exposure EV100 13.5. The sun defaults to 100,000 lux; `BISTRO_SUN`
overrides it for static-environment comparisons.

## Validation viewpoints

The static cameras are seven named placements:

| View | Camera | Notes |
| --- | --- | --- |
| Bookshop | preset 0 | Default; the LIBRAIRIE storefront and street |
| Courtyard | preset 1 | Wide courtyard with red awnings and the scooter |
| Le Paris Club | preset 2 | Close view of the green Le Paris Club restaurant |
| Terrace | preset 3 | Cafe terrace tables and the narrow street |
| Archway | preset 4 | The stone archway leading out of the courtyard |
| Bar | preset 5 | Inside the bistro: the bar and the laid tables, from beside the door |
| Dining room | preset 6 | Inside the bistro from its far end: the door and the windows of both fronts |

The five on the street use the captured X/Z position, the Street preset's
height (`2.9985719`), and its tilt (`0.2471` deg). Cap 1 and Cap 7 were
removed. The two inside are at eye height for the scene (it is built about
1.6 times life size: a chair is 1.8 m high).

## Known issues / current limits

- Normal maps need textures prepared by the current `bistro_texprep`. With
  textures from before 2026-12-05 the scene looks lit from below: run
  `cargo run -p bistro_texprep --release -- --redo-normals assets/bistro/Textures`
  (or start with `--no-normals`).
- Fake GI is disabled by default (`BISTRO_FAKE_GI=1` enables it at 15%). Its
  spot lights point upward by construction, so full strength reads as light
  from below.
- Reflections outdoors come from one cubemap taken on the square: right in
  direction, roughly right in place, and the square's wherever you are.
- With the day cycle running, a new cubemap of the street is taken every few
  seconds: six single frames that take about twice as long. It is what the
  benchmark's 1% low now shows, because the tour runs through dusk: 36 FPS
  against 64 without the cubemap on the RX 6850M XT (average 84 against 89),
  7 against 15 on the A18 Pro. `BISTRO_STREET_PROBE=0` leaves it out.
- With auto exposure on, the picture takes a second or two to settle after a
  jump between a bright and a dark place (stepping in from the street).
- Walk mode has floor clamping only. It does not collide with walls, curbs,
  steps, or props; use Fly mode to reach upper floors.
- While the day/night cycle runs, the manual sun sliders are overridden by the
  cycle; dragging one disables the cycle and returns manual control.
- With cloud shade on, a cloud shades the whole scene at once (no shadow
  edge crosses it), the clouds are not in the sky light, and a screenshot
  depends on where the clouds have drifted to. It is off by default, so
  pictures match from run to run; the sky itself still shows the clouds
  (`BISTRO_CLOUDS=0` for an empty sky).
- Leaves, plants and curtains do not let light through by default. With
  translucency on (the menu's row, `BISTRO_TRANSLUCENCY=1`) their
  brightness depends on the light behind them and does not hold steady
  across the AO techniques and lighting conditions; it is not part of the
  benchmark or of the reference scene (`remaining-work.md`).
- Solari is slow, and grainy without a denoiser; it does not run on DX12 or
  on the Iris Xe, leaves the trees without shadows, and on the A18 Pro lights
  with the sun only; see Solari above. Under it
  the scene is darker in the shade than rasterised: the sky light is traced,
  and the rasterised picture's light probe is not used.
- CORTAO is the demo's AO since 2026-12-06 (it was Bevy VBAO): it costs the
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
  wired in. The package does not carry Ray Reconstruction's library
  (`nvngx_dlssd.dll`) yet: it runs where NVIDIA's driver has fetched its own
  copy, and reports "runtime not found" elsewhere.
- The scene is about 3.7M triangles and ~745 MB of assets (1.8 GB of BC7
  textures once `bistro_texprep` has added mips); expect a slow first load and
  several GB of VRAM. The textures are held on the GPU only (see "Scene
  textures live on the GPU only" above); the meshes are in memory twice.
- **DX12 used to be 2-4x slower than Vulkan** because Bevy turned bindless
  materials off on DX12. The workspace patches Bevy for that
  (`patches/README.md`): AMD DX12 went from 35 to 70 FPS. The Iris Xe on DX12
  went from 4.7 to 15 FPS with that, and to 21.1 FPS (driver 32.0.101.7095)
  with reused upload buffers in the `wgpu-hal` patch and direct drawing
  (above). Vulkan is 22.6 FPS there and still the launcher's default.
- **XeSS on the Iris Xe needs Intel's own driver bound to the GPU.** The
  ASUS driver 31.0.101.3962 returns `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`.
  Installing Intel's driver is not enough on the validation laptop: the ASUS driver
  matches the GPU's full hardware id, so Windows ranks it higher and Windows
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
  The main pass drops from 19 to 11 ms, but the frame rate stays at ~21 FPS.
  See the performance baseline.

## Validation

Validated on the RTX 4090 at 1600x900, Windows 10, NVIDIA 580.88, Bevy 0.20.1:

| Backend | Scene | VBAO/Off | CORTAO | FSR 3.1 | DLSS | FG |
| --- | --- | --- | --- | --- | --- | --- |
| Vulkan | Loads | Works | Works | Works | Works | Works |
| DX12 | Loads | Works | Works | Works with static DXC | Works | Works |

The validated views are the ones in the table above; camera 90/180 and the
unmodified upstream presets 2/3 are not valid for this asset layout.

See [`support_matrix.md`](support_matrix.md) for the full feature/platform
matrix.

Performance baseline (Intel Iris Xe, RTX 3050 Ti, RX 6850M XT; Vulkan and
DX12; every AO technique and upscaler) with frame-phase analysis and Iris Xe
tuning: [`perf-baseline-2026-12-05.md`](perf-baseline-2026-12-05.md).
Reproduce it with `scriptsench_matrix.ps1 -GpuTimings`.

## License / attribution

Amazon Lumberyard Bistro is CC BY 4.0. The conversion is by qian-o/GLTF-Assets.
The environment maps, fake-GI light rig, sun transform, bookshop camera preset,
and material-handling reference come from DGriffin91/bevy_bistro_scene
(Apache-2.0). The San Giuseppe Bridge HDRI is by Greg Zaal / Poly Haven, CC0.
Keep the notices from
`assets/bistro/LICENSE.txt` and `assets/bistro/ATTRIBUTION.md` with any
redistribution of the assets. See [`../THIRD_PARTY_LICENSES.md`](../THIRD_PARTY_LICENSES.md).
