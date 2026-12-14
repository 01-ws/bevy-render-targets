# What a game renders, and what shows it here

The direction since 12 December 2026: scene fidelity, correct rendering
and variety of features come first; each demo is there to show a feature;
there are effects to show everything; and no rendering crate is missing that
any video game would have. Frame generation matters less.

This page is the list that follows from it: what a game's renderer does,
what stands behind each thing in this workspace, which scene shows it, what
checks it, and what is missing. It was made by reading the workspace's
sources on 12 December, not from memory: "not used" means no source file of
the demo or of the scene crates names it. Work is taken from its gaps
([remaining-work.md](remaining-work.md), "What comes first").

**Behind it** is one of: a crate of this workspace; Bevy 0.20.1 itself (the
rule is to use Bevy's own before writing one); an add-on; or nothing.

## Light and shadow

| What | Behind it | Shown by | Checked by | Missing |
| --- | --- | --- | --- | --- |
| Sun, cascaded shadows, their quality | Bevy | Every scene | The test machines' pictures | |
| Sky light, sky, time of day | Bevy's atmosphere, patched (W26) | Every outdoor scene; the Classroom's day and night | Pictures | Clouds do not shade the sky's light (W32) |
| Lamps (point and spot lights), their shadows | Bevy | The Bistro's street lamps; Sponza's ten thousand candles, each a point light | Pictures, the benchmark | Sponza's sconces and lanterns are unlit models (S9) |
| Area lights | Bevy (`RectLight`), from a pack's `[[light]]` | The Gallery | Pictures on one GPU | They cast no shadow (Bevy) |
| Contact shadows | Bevy, patched (P6) | The Bistro, as a setting | Pictures | |
| Soft shadows with a penumbra | Bevy (experimental PCSS) | Nothing | Nothing | Not used |
| Ambient occlusion | `bevy_cortao`, `bevy_render_targets` (CACAO, HBAO), Bevy (VBAO, patched P14) | Every scene, as a setting | A GPU test against a known answer; one under an upscaler | CACAO shows half the occlusion there is |
| Reflection probes | Bevy, patched (P3) | The Bistro's street | Pictures | One scene |
| Screen-space reflections | Bevy | Nothing | Nothing | **Not used.** Water mirrors by a second view of its own |
| Baked light (lightmaps, irradiance volumes) | Bevy has both | Nothing | Nothing | **Not used.** Sponza's aisles are lit by the sky alone (S10) |
| Ray-traced lighting and its denoisers | `bevy_solari` through `bevy_render_targets` | The Bistro | Pictures, the benchmark | Vulkan only; sun only on the A18 Pro |
| Things that glow | Bevy | The Bistro's signs; the Range's dark box | Pictures | They light nothing without ray tracing |

## Surfaces

| What | Behind it | Shown by | Checked by | Missing |
| --- | --- | --- | --- | --- |
| Textured, normal-mapped surfaces | Bevy | Every scene | Pictures | |
| Glass and what is seen through it | Bevy's transmission, patched (P4, P5) | The Bistro's windows and bottles; the Range's pane | A GPU test under an upscaler | No refraction of what is behind other glass |
| Leaves and cloth that light goes through | Bevy (diffuse transmission); from a pack's `[[material]]` | Leaves and curtains, as a setting; the Gallery's paper screen, with a shadow through it | Pictures | |
| Lacquer, brushed metal, depth in a flat surface | Bevy (clearcoat, anisotropy, parallax mapping); a height map from a pack's `[[material]]` | The Gallery | Pictures on one GPU | Brushed metal was white wherever a lamp reached it, in any build without one of Bevy's optional features and on any camera with a normal prepass (P22; patched, and tested). The cobbles' depth is not judged |
| Decals (marks, stains, bullet holes, painted lines) | Bevy (forward decals), from a pack's `[[decal]]` | The Gallery, on a wall and on a floor | A GPU test of a forward decal under an upscaler: right (41 dB) | Clustered decals are not tried |
| Tinted glass, one pane behind another | Bevy (`AlphaMode::Multiply`), from a pack's `[[material]]` `blend` | The Gallery's four panes | Pictures on one GPU | |
| Many blended layers in the right order | Bevy (order-independent transparency) | Nothing | Nothing | Not used |
| Ground without a repeat, and with shapes from any distance | `bevy_textures` | The Harbour's sand, rock and rust; its stone and planks by the wander alone | 11 tests; pictures and a measured repeat on one GPU | Deferred shading draws the material as it was |
| Water | `bevy_water2` | The Harbour; Sponza's high water and flood | 36 tests; pictures on one GPU | Waves do not know the land; nothing gets wet |
| Wet surfaces, puddles | `bevy_render_weather` | Every outdoor scene, in rain | 9 tests; pictures | Barely shows in Sponza |

## Air, sky and weather

| What | Behind it | Shown by | Checked by | Missing |
| --- | --- | --- | --- | --- |
| Clouds | Code in the demo (`clouds.rs`) | Every outdoor scene | Pictures | **Not a crate.** Their shade has no edge |
| Mist and distance fog | `bevy_render_weather`, on Bevy's `DistanceFog` | Every scene, by the weather | Pictures | |
| Fog with depth, shafts of light | Bevy (`VolumetricFog`, `VolumetricLight`, `FogVolume`), patched (P21); from a pack's `[[fog]]` and `[effects.air]` | No scene yet: tried in the Classroom, where it is a sunlit haze by the windows | A GPU test under an upscaler: right (35 dB against the picture at full resolution) | **In no scene.** Bevy lit a fog volume as if all of it lay before the light: fog was dark and no shaft showed (P21) |
| Rain, lightning, wind | `bevy_render_weather` | Every outdoor scene | Tests of its state; pictures | Rain from above reads as an overlay |
| Snow, dust, sand | Nothing | Nothing | Nothing | Not there |

## Effects

| What | Behind it | Shown by | Checked by | Missing |
| --- | --- | --- | --- | --- |
| Particles: fire, smoke, sparks, dust, spray, splashes | Nothing here. Bevy has none. `bevy_hanabi` 0.20 is the add-on for this Bevy and is not a dependency | The Range's sparks, which are 96 baked shapes and not particles | Nothing | **The largest gap.** No fire or smoke (Sponza's candles are lights and models), no spray where the flood breaks, no splash where rain lands |
| Things breaking, a blast | `bevy_render_geometry_cache` could play one | Nothing | Nothing | Not made (S8) |
| A simulated mesh | `bevy_render_geometry_cache` | None now | 3 tests; pictures | 56 ms on the main thread when the mesh is replaced |

## What moves and what is many

| What | Behind it | Shown by | Checked by | Missing |
| --- | --- | --- | --- | --- |
| A figure on a skeleton | Bevy | The Range's flag, which is a strip on eight joints | A GPU test of what a skin's motion does to every upscaler | **No character anywhere**: nothing walks |
| Morph targets | Bevy, patched (P18) | None now: Sponza's knight was dropped | The same test, with a morph | |
| Played animation | Bevy | The Range | A replayed picture at a known moment | |
| A forest, grass | `bevy_vegetation` (grown), `bevy_render_scatter` (placed, growth rules) | The Forest | 7 vegetation tests, 11 growth tests; pictures on an RTX 4090 | No cross-fade between levels, no impostors for the far forest. Leaves sway in the wind (seen, not measured) |
| Ground with height | `bevy_terrain` | The Forest | 14 tests; pictures on an RTX 4090 | One terrain per scene; no holes (caves, overhangs); not yet tried on the test machines |
| Levels of detail of one model | Bevy (`VisibilityRange`, meshlets) | Nothing | Nothing | Not used outside scatter's own rule |

## The camera and the picture

| What | Behind it | Shown by | Checked by | Missing |
| --- | --- | --- | --- | --- |
| Exposure that adapts, tone mapping | Bevy, patched (P13) | Every scene | Pictures; the replay holds it | |
| Bloom | Bevy, patched (P17) | Every scene, as a setting | Pictures | |
| Depth of field | Bevy, patched (P19) | Nothing | A GPU test under an upscaler: it blurred the wrong part of the picture, and is right now | **In no scene yet.** The bokeh mode is not tried |
| Motion blur | Bevy, patched (P20) | Nothing | A GPU test under an upscaler: nothing that moved was blurred, and it is now | **In no scene yet.** The Range is the scene for it |
| Colour grading | Bevy (`ColorGrading`) | Nothing | Nothing | **Not used.** No scene has a look of its own |
| Vignette, chromatic aberration, lens distortion | Bevy (`effect_stack`) | Nothing | Nothing | **Not used** |
| Lens flare, film grain | Not in Bevy 0.20 | Nothing | Nothing | Not there |
| Anti-aliasing | Bevy TAA, or off | Every scene | Pictures | FXAA, SMAA and sharpening are in Bevy and are not offered |
| Upscaling | `bevy_upscalers` | Every scene | 18 GPU tests, four of them of what moves | [remaining-work.md](remaining-work.md) |
| HDR to the display | Not in Bevy 0.20 (B34) | | | Waits for Bevy |

For every row that says "Bevy" and "not used", the first question is not
how to write it. It is whether it is right in a view drawn below its textures'
size, which is what every upscaler makes of a view. Three of Bevy's effects
that were in use were not (P4, P5, P6). Of the unused ones, three were
tried on 12 December (`bevy_upscalers/tests/app.rs`): fog with depth and a
forward decal are right; depth of field and motion blur were not (P19, P20;
patched). Screen-space reflections, the lens effects, colour grading, FXAA
and SMAA have not been tried.

A camera's effects are one component of `bevy_render_targets` since that
day, `CameraEffects`: depth of field, motion blur, fog with depth and the
sun's shafts in it, vignette, chromatic aberration and a grade. It sets
Bevy's own components and keeps the fog's volume around the view; a game
has them by naming them, and has them right under an upscaler.

## Making a scene and a benchmark

| What | Behind it | State | Missing |
| --- | --- | --- | --- |
| A scene as a folder with a manifest | `bevy_render_packs`; `bevy_render_targets::dress` makes the scene of it | The view, the sun, cameras and an orbit, layers, water, sequences, scatter, lamps, decals, fog, material extras, a camera's effects and what the scene needs are in `pack.toml`; 18 tests | Particles and a tour cannot be written in a manifest. Most of what turns a manifest into a scene is still the demo's |
| A benchmark | The demo (`bench.rs`, `tour.rs`) | The tour is the Bistro's and is code | **No other scene has a tour.** A pack cannot bring its own benchmark |
| A picture of a known moment, a plan of pictures | The dev API's replay; capture plans | Work for every scene | |
| A scene made by a script | `scripts/range/make_range.py`, `scripts/gallery/make_gallery.py` | The Range, the Gallery | |

## What each scene is for

| Scene | What it shows | What it has that no other has | What it ought to show and does not |
| --- | --- | --- | --- |
| Harbour (with the demo) | Water: a swell, a shore, floating things, a wake, a basin that fills | The swell and filling water | Shelter behind the pier; wet sand; spray |
| Classroom (downloaded) | An interior by daylight: sun through windows, sky light, ambient occlusion, day and night | The only interior | Shafts of light in the room's air; bounced light, which an interior is made of |
| Bistro (pack) | The reference: every technique, ray-traced lighting, glass, a reflection probe, lamps, signs, the benchmark's tour | Solari, the probe, the tour | |
| Sponza (downloaded) | Layers switched in and out; standing water; weather under a roof | The layers | Fire on its candles and smoke from them; its lanterns lit; baked or bounced light in its aisles |
| Forest (with the demo) | Ground, trees, grass and stones the engine makes as it runs; a stream that runs down its bed and a pond that mirrors the trees ([forest.md](forest.md)) | Terrain, grown plants, wind | Light bounced off the canopy onto the floor; mist between the trunks; the far forest past the terrain's edge |
| The Range (ships, in the Proving Ground) | Movement at speeds one can name, for upscalers | Everything that moves | Motion blur; real particles; a character |
| The Gallery (ships, in the Proving Ground) | Surfaces side by side under area lights: roughness, metals, lacquer, brushed metal, glass, glow, depth in a flat surface, decals, cut-outs, blended panes, light through paper ([gallery.md](gallery.md)) | Area lights, decals, clearcoat, anisotropy, parallax | Glow bars that differ; cobbles whose depth shows |

## Features with no scene at all

Screen-space reflections. Baked light. Order-independent transparency. Fog
with depth and shafts of light (it works; no scene has it on). Particles of
any kind. A character. Terrain. Depth of field, motion blur, colour grading,
vignette and chromatic aberration (a camera has them by `CameraEffects` and
a pack by `[effects]`; no scene sets them). Lens distortion. FXAA, SMAA and
sharpening. Snow.

## The order this suggests

1. **Switch on what Bevy has**, one effect at a time, each tried under an
   upscaler before it is offered (the question above), each given a place
   in the settings, in a pack's manifest and in a scene that is the right
   one for it: depth of field, motion blur, fog with depth and shafts of
   light, screen-space reflections, decals, colour grading, the lens
   effects, FXAA and SMAA. No new crate is needed for any of them; what is
   needed is the integration and the proof.
2. **Particles**, with `bevy_hanabi` as the thing itself and a thin layer
   here for what a scene needs of it (emitters in a manifest; the weather's
   wind and rain; an upscaler's reactive mask, which is what blended
   particles need and have not got): candle flames and smoke, rain's
   splashes, the Range's sparks.
3. **Clouds as a crate**, out of the demo.
4. **A scene of surfaces**, made by a script as the Range is: a board of
   materials (clearcoat, anisotropy, parallax, glass, glow) with decals on
   it, area lights over it. Built since: it is the Gallery
   ([gallery.md](gallery.md)).
5. **A character**: a walking figure, which needs an asset whose licence
   lets it be passed on.
6. **Terrain**: ground with height, its material by slope and height,
   scatter on it. The largest piece, and a scene to go with it.
7. **A tour and a benchmark in the manifest**, so that every scene can be
   one.

4, 5 and 6 are new scenes or assets and wait for a decision on the
line-up.
