# Remaining work and release status

Status: 13 December 2026, Bevy 0.20.1 / wgpu 30. **Not released, and not
ready to be.** Validation hardware is listed in
[support_matrix.md](support_matrix.md); the RTX 4090 is the 4K reference
machine, and its earlier DLSS results are historical. Each item below cites
the document that holds its evidence.

## What comes first

The ranking, set on 12 December. First: **the product is the render targets
and the whole integration of rendering techniques, and they are to be valid
on every backend**; the scenes are examples and testers. Then: **scene
fidelity, correct rendering and variety of features; scene and benchmark
authoring; each demo there to show a feature, with effects to show
everything; no rendering crate missing that any video game would have. Frame
generation matters less.** Together:

1. **What a game renders and this workspace cannot, or does not show.**
   The list is [coverage.md](coverage.md): no particles, no character, no
   terrain, and a dozen of Bevy's own effects that no scene switches on
   (depth of field, motion blur, fog with depth and shafts of light,
   screen-space reflections, decals, colour grading, lens effects). Each is
   offered only once it is right under an upscaler.
2. **What a scene renders wrongly.** A scene is the proof of a feature, so
   a fault in one is a fault in what it shows.
3. **How a scene and a benchmark are made**: what a pack's manifest can
   say, a tour for every scene.
4. **The techniques' validity on every backend**, with numbers, as before.
   What is open there is in the table below.
5. **Then:** hosting the packs, the release package, the names and the size
   of the demo's files, the guides. Nothing here is dropped.

Not worked on unless asked: frame generation in motion.

"Valid" is to be shown and not said: a check for each technique on each
backend, with a number where there can be one.

### How valid each technique is known to be

| Technique | What checks it | Standing | Known faults, not yet closed |
| --- | --- | --- | --- |
| CORTAO, VBAO, CACAO, HBAO | Since 12 December a GPU test against an answer that is known (`bevy_render_targets/tests/ao.rs`: a folded screen whose occlusion can be written down), on Vulkan and DX12; the test machines' pictures and the Bistro's benchmark on four GPUs and three backends; a comparison with a ray-traced reference under Vulkan; one GPU test of VBAO under an upscaler | Run everywhere but CACAO under Vulkan on Windows, which is unvalidated. Of its light a side of the screen should keep 0.746: CORTAO 0.704, HBAO 0.773, VBAO 0.845, CACAO 0.88 to 0.89 (RTX 4090, the same under both backends). Open wall keeps all of it under three, 0.992 under VBAO | VBAO took a thirty-second off every open surface, left over from P14; put right (0.973 to 0.992). CACAO shows half the occlusion there is, and is the only one that differs between two runs. VBAO shows two thirds. Not yet on the test machines' GPUs. `ambient_occlusion_stays_where_it_is` measured the rounding of its own picture until 12 December (CHALLENGES.md, B51, K14). Its scene is a grey folded screen now. Under FSR 3.1 at Performance 0.17 of the occlusion is somewhere else and 0.89 of its amount is there, on Vulkan and DX12. CORTAO: hedges 2 to 9% too dark; its debug views cover a corner under an upscaler. |
| FSR 1, FSR 3.1, FSR 4, DLSS, XeSS, MetalFX | 14 GPU tests on **still** scenes (the same picture, lights, glass and occlusion stay where they are) and four on what moves (a thing, the view, a skin, a morph target). They run for every technique the build and the GPU have. Also the test machines' pictures of the Range. Since 12 December all of it runs on DX12 too: until then every one of these tests was skipped there (CHALLENGES.md, W2). | Still and moving: 25 of 25 on the RTX 4090 under Vulkan and DX12 with XeSS and DLSS built in, 23 of 23 in the default build. Since the evening of 12 December the tests of lights, glass, depth of field, fog with depth, decals and motion blur run every technique the machine has. Until then they ran FSR 3.1 only (table below). FSR 3.1, DLSS and MetalFX leave nothing behind what moves; XeSS leaves up to 9.4% of the wall's level in its darkest column (below). | On DX12 a morphed mesh did not morph at all, with or without an upscaler; it does now (P18). XeSS's second outline behind fast things is XeSS's own once it is told the exposure (X8, [xess.md](xess.md)). The facade cannot tell it without this workspace's patch to Bevy's auto exposure (B52). FSR 4 has not been through the tests of what moves. It runs on a Radeon under Windows only ([fsr4.md](fsr4.md)), which the test machines do not have today. DLSS has been through them on the RTX 4090 and the RTX 3050 Ti. FSR 3.1 at Quality on Metal: a 1% low of 29 where the rest are 45 to 54. FSR 3.1 at Performance loses the thin posts behind a fence on RADV. FSR 1 at a quarter of the pixels gains nothing under DX12 on the RTX 3050 Ti. |
| Frame generation (FSR, DLSS) | The Bistro's benchmark; x2 measured, x3 and x4 not. FSR's interpolation alone: 6 GPU tests on made-up frames (a pan and a moving thing land half way, the interface stays, a cut repeats) | Not judged in motion in an application: it needs a window, which the test harness has not. The RTX 3050 Ti's pictures of the Range with it on are in and not yet read | What a turn does to it is not known. Nothing checks that what Bevy's frame hands it (motion, depth, the view) is what it needs; the upscalers are handed the same and are checked. |
| Solari and its denoisers (SVGF, DLSS RR, MetalFX) | The test machines' pictures and benchmark | Right under Vulkan | On the A18 Pro it lights with the sun only. None under DX12 (wgpu). No leaf shadows. |
| Weather | 9 tests of its state; the test machines' pictures on every backend | Rain, mist, cloud cover and lightning run everywhere | Sky light under cloud is a clear sky's (W32). Wet surfaces barely show in Sponza. Rain from above reads as an overlay. |
| Water | 5 tests; pictures mostly from the RTX 4090 | The level sheet runs on every backend since the sampler fix on Metal | White water in the sun is grey-green where it should be dark. No refraction of what is behind other water. |
| Sky and clouds | Bevy's atmosphere; the clouds are code in the demo, not a crate | Run everywhere | Clouds do not shade the sky's light; cloud shade has no edge. If the clouds are product, they want a crate of their own. |
| Scatter | 6 tests of the rule; the test machines at four details on five pairs | The same counts and picture everywhere, no stalled frame | One quit on the Iris Xe at High, not reproduced. No cross-fade, no impostors. |
| Geometry cache, baked animation | 3 tests; the test machines' pictures | Play on every backend | 56 ms on the main thread when the mesh is replaced, on the A18 Pro. |
| Scene packs | 17 tests; the test machines' installs | Right on every machine | None open. |

The check for movement exists since 12 December: four tests in the
upscalers' suite. A dark panel with bars three pixels wide crosses a wall at
a fixed step a frame. The picture taken on its way is held against the
same crossing with no upscaler: nothing behind it, the panel where and as
wide as it is, its bars its bars. What takes it across is in turn the
panel's own place (`what_moves_leaves_nothing_behind`), the view
(`a_view_that_moves_...`), a joint it is skinned to (`a_skin_that_moves_...`)
and a morph target (`a_morph_that_moves_...`). Those are the four ways Bevy
has of making a motion vector. Every technique the build has and the GPU runs is
put to each. Nothing in the scene is lit, so it measures where things are
and not how Bevy lights a wall.

| Technique | Left behind (darkest column) | The bars off | Where |
| --- | --- | --- | --- |
| FSR 3.1, all four | 0.0% | 0.44 to 0.57 | RTX 4090 (Vulkan, DX12); panel and view also on the BC-250 (RADV), A18 Pro (Metal), RTX 3050 Ti and Iris Xe (Vulkan) |
| MetalFX, panel and view | 0.0% | 0.49 to 0.55 | A18 Pro (Metal) |
| XeSS at Quality, all four | 0.5 to 1.7% | 0.47 to 0.54 | RTX 4090 (Vulkan, DX12) |
| XeSS at Performance, all four | 2.6 to 7.6% | 0.47 to 0.51 | RTX 4090 (Vulkan, DX12) |
| XeSS, panel and view | 0.6 to 8.5% on the RTX 3050 Ti, 0.0 to 4.1% on the Iris Xe | | Vulkan, 12 December |
| XeSS, all four, each picture of the same frame | 0.0 to 9.4% at Quality, 0.0 to 5.7% at Performance | 0.42 to 0.59 | RTX 4090 (Vulkan, DX12), evening of 12 December, three runs |
| DLSS at Quality, all four | 0.0 to 0.4% | 0.45 to 0.49 | RTX 4090 (Vulkan, DX12) |
| DLSS at Performance, all four | 0.0 to 0.1% | 0.36 to 0.51 | RTX 4090 (Vulkan, DX12) |
| The test machines at `42c37b1`, all four, each technique it has (their logs) | FSR 3.1: 0.0% everywhere. DLSS on the RTX 3050 Ti: up to 0.5%. XeSS: up to 6.4% on the RTX 3050 Ti, 4.9% on the Iris Xe. MetalFX: up to 1.1% | 0.44 to 0.60 | RTX 3050 Ti (Vulkan, DX12: 25 of 25), Iris Xe (Vulkan: 23 of 23), BC-250 (RADV: 23 of 23), A18 Pro (Metal: 23 of 23), evening of 12 December. The panel is within one column of its marker on every one |
| FSR 3.1 with no motion vectors (the test of the test) | up to 36% | 0.96 to 1.23, which fails it | RTX 4090, BC-250 |

So XeSS's outline has a number, where FSR 3.1 and MetalFX leave nothing,
with the panel itself as right as theirs. It is not the same in two runs of
the same thing (2.9% and then 1.1% on the RTX 3050 Ti). At Performance
it comes within sight of the test's bound of a tenth. XeSS needs
`--features xess` and `BEVY_RENDER_TARGETS_XESS_DLL`; DLSS
`--features dlss` and the SDK. Not yet through it: FSR 4, and frame
generation, which needs a window.

Which frame a picture is of was the tests' own fault until the evening of
12 December (CHALLENGES.md, K15). A picture is read back some frames after
it is drawn: two on a quiet machine, more than thirty on this one with a
game running. The tests took "the picture after thirty steps". So the
panel was looked for where another frame had it, and four of the five
failed for every technique. A marker as wide as the panel now goes as it
goes, drawn over the picture by a second camera that nothing upscales. The
picture that shows the marker at step 30 is the one that is kept. The
panel has to be within three columns of its marker; a frame late would be
seven. With every technique it is within one.

The effects that read the depth or the motion of an upscaled view, each
technique at Performance against the same at full resolution (RTX 4090,
Vulkan and DX12, 12 December):

| Effect | FSR 3.1 | XeSS | DLSS | Asked |
| --- | --- | --- | --- | --- |
| Lights | 45.5 dB | 53.4 to 54.6 | 46.5 to 46.8 | 30 |
| Transmission | 40.4 | 34.9 to 42.6 | 39.0 to 39.5 | 30 |
| Depth of field | 38.5 | 38.3 to 38.5 | 38.5 to 39.8 | 35 |
| Fog with depth | 35.4 | 36.1 to 37.2 | 37.3 to 38.5 | 30 |
| A decal | 41.5 | 42.6 to 43.1 | 40.5 to 45.3 | 30 |
| Motion blur: columns of the panel's edges, 6 at full resolution | 8 | 8 to 9 | 7 to 8 | 3 to 12 |

What the test machines' first whole runs found (12 December) was not
what it looked like. Two of these tests and the occlusion test failed on
every machine in `cargo test --workspace` and passed alone, with the same
numbers to seven digits. Three reports called it a matter of order. It
is the build: the workspace's has Bevy's `dfg_lut`, which every application
has, and the crate's own had not (CHALLENGES.md, K14). With it a lit wall is
not one level, which the test of what moves took for something left behind
(0.0106 against a bound of 0.01, with no upscaler at all). The
occlusion test's sum was the rounding of its picture (B51). Both tests are
changed, the crate's own build has what applications have, and both builds
are run. On the RTX 4090: 18 of 18 in each, under Vulkan and DX12.

## Where the product stands

| Area | State |
| --- | --- |
| Render targets (ambient occlusion, upscalers, Solari and its denoisers) | Built and validated across four GPUs and three backends, as [README.md](../README.md) tabulates. The open items are in "Open defects and limits" below; none is new. |
| Scene packs and the main menu | The packs are built and validated on every machine of the test machines: download from the publisher, checksum, prepare, the reduced-texture variant, a pack that brings itself up to date. The main menu is built (`crates/bistro_demo/src/main_menu.rs`). Its present form (13 December) has been seen offscreen on the RTX 4090 under Vulkan, and not in a window or on the test machines ([packs.md](packs.md)). The Bistro cannot be downloaded yet (see blockers). |
| Demos | Five. **The Proving Ground** comes with the engine (`assets/packs/proving-ground`). It is two yards in one demo: the Range, things that move, for judging upscalers ([range.md](range.md)), and the Gallery, every kind of surface side by side ([gallery.md](gallery.md)). The Classroom (97 MB) and Sponza are downloaded from their publishers. The Bistro and Jungle Ruins are packs put into `packs/` by hand. Sponza has six layers: five of Intel's add-ons, the flood among them, and the engine's own standing water. **Jungle Ruins is the demo for weather**: its whole placement, drawn by the scatter crate's rule at one of four detail settings (below). Two of Intel's Sponza add-ons are not in: the explosion, and the animated knight, which was in and was dropped (13 December). |
| Weather | First version, 11 December ([weather.md](weather.md)): rain kept out from under roofs, wet surfaces, mist, cloud, lightning. Seen on NVIDIA under Vulkan and on Metal. Its list of what it does not do is long. |
| Water | First version, 11 December ([water.md](water.md)): flow, depth, foam, rain, a planar reflection. Seen on NVIDIA under Vulkan only. |
| Front end | The main menu and the menu bar work and have had one pass for wording a person can read. The menu bar is still laid out for the Bistro's settings. |
| Dev harness | A local API that does everything a person can, with or without a window ([dev-api.md](dev-api.md)). This is what the test machines test through. |
| Code | The libraries are in fair order. The demo is not: 27,000 lines, three files over 3,000, still named `bistro_demo` with over a hundred `BISTRO_*` settings, and Bistro-only code (its street probe, material repairs, texture preparation, scripts) in the engine and not in the Bistro's pack. |
| Package | `cargo xtask dist` has not been run since the scenes became packs. |

## Not built yet

From here down is the secondary list, but for the defects and gaps of a
technique, which are primary wherever they stand.

| Item | What it is |
| --- | --- |
| Jungle Ruins, to the horizon | The scatter crate draws the scene's whole placement by a rule. But each copy drawn is an entity and a far tree is still a mesh: the forest thins with distance (J8). It needs impostors or merged far cells, the outer ground (J3), and a hosted converted cut for the pack to download (J6). |
| Sponza's flood, hosted | The flood plays ([geometry-cache.md](geometry-cache.md)): Intel's 5.5 GB Alembic converted to a 592 MB cut and played by `bevy_render_geometry_cache`. What is missing is somewhere to download the cut from: it is on the development machine and put into the pack by hand. Everywhere else the layer says "not installed". It also reads its whole file into memory. |
| Sponza's explosion | Two hundred frames of a volume (VDB). First try: convert to 3D textures and play through Bevy's own `FogVolume` density texture, before writing any volume renderer. |
| Weather, second pass | Cloud in the sky's light (W32), puddles and splashes, wind in foliage and cloth. Rain that is drops in space and not streaks on spheres (from above it still reads as an overlay). Lightning that is a bolt: a low light with shadows of its own, the cloud lit from inside, the rain lit. Today it is the light from above that keeps rain out, made bright, which every reviewer reads as a mask. |
| Water, second pass | A flow that goes round things, wetness above the water line, the sky with its clouds in the mirror. |
| Tours | The benchmark's camera tour exists for the Bistro only. |
| The Range, second pass | The Range is in ([range.md](range.md)), as one of the two yards of the Proving Ground. It comes up whole on Metal and RADV, and a picture of it can be taken at a known moment, as bright in every run. Not built: a number for what an upscaler did to it (today the pictures are compared by eye), a way to stop or slow the clip from the menus, a character, real particles (Bevy has none), a tour. Open from its first use: a faint second outline behind the 16 m/s cart with XeSS on the RTX 4090 and with FSR 3.1 on RADV (the WGSL port), not on the RTX 4090 with FSR 3.1. FSR 3.1 at Quality on Metal has a 1% low of 29 where everything else has 45 to 54. No machine that has seen it has frame generation. DLSS has not been on it (the RTX 3050 Ti's report is not in). |
| A guide to the demo | [bistro.md](bistro.md) is the Bistro's; its controls and settings hold for every scene. Nothing tells a person about the main menu, the Scene menu's weather and scatter rows, or the layers except [packs.md](packs.md) and the notes of each crate. |
| A pack catalogue | The main menu lists the packs whose manifests come with the engine (`assets/packs`) and the packs put into `packs/`. Finding new ones from a remote list is not built. |
| The names | `bistro_demo`, `BISTRO_*`, `bistro.*` in the dev API: to be renamed with the old names kept as aliases. |

## Jungle Ruins: where it stands

The first pass (11 December) chose 100 thousand of the scene's copies and
their meshes by hand, from the authored view. The test machines' numbers showed
what that was: 57 million triangles whatever the GPU. Every machine but
the RTX 4090 waited on its GPU at 4 to 16 frames a second (Bevy batched and
culled all of it; it was the budget, not the drawing). The rule since
12 December: nothing is reduced for a GPU by hand; it is done by a rule, in
the engine.

It is now ([scatter.md](scatter.md)). The pack carries all 8,674,676 copies
and every mesh with levels made by one rule. The scatter crate decides
as it runs what is drawn, from each copy's size on screen, at one of four
detail settings that every measurement names. 290 frames a second at Medium
on the RTX 4090 where the first pass gave 100. What is left:

| Issue | State |
| --- | --- |
| J1. Detail chosen once, from the authored view | **Done**: chosen as it runs, from where the camera is. |
| J2. 100 thousand of 8.67 million copies | **Done** as to the files: all of them, moss, sorrel, nettle and anthurium too. What is drawn is the rule's. |
| J3. The middle kilometre of ground only | Open. `Terrain_Extended` (5.9 million triangles, the outer three kilometres) is left out, so trees past the middle kilometre stand over nothing. |
| J4. The river and the creek are painted planes | Open. Not the water crate's water. |
| J5. Leaves are flat cut-outs | Open. Their translucency was dropped with the glass it was exported as; no light comes through a leaf. Nothing sways. |
| J6. Not hosted | Open. Put into `packs/jungle-ruins` by hand, a gigabyte. Plain CC BY 4.0, so a converted cut can be hosted with its credit. With hosting, the textures could stay as published and be reduced on install like Sponza's; they are scaled to 2048 and 1024 in the conversion now. |
| J7. Rain's cost | Was 40%; 17% at Medium on the RTX 4090 (290 to 242), and 8 to 15% on the test machines' GPUs. The roof test still draws the scatter again from above, and does not keep the rain out (J13). |
| J8. The far forest is thin, and far plants are stems | Open, and the largest fidelity gap. A tree's coarsest mesh is some thousands of triangles, so the rule draws fewer of them with distance where a forest should close; saplings at their coarsest are mostly stem. From the top of the pyramid the middle distance reads as sticks. It wants impostors, or cells merged into one mesh each: neither exists in Bevy or here. |
| J9. Not seen on any GPU but the development machine's | **Done** (12 December; the table is in [scatter.md](scatter.md)). The same picture and the same counts on NVIDIA under Vulkan and DX12, Iris Xe, RADV and Metal; no stalled frame; every machine waits on its GPU. At "The ruins": the BC-250 holds 60 at Medium and 30 at High; the RTX 3050 Ti holds 30 at Medium under Vulkan; the A18 Pro and the Iris Xe hold 30 at nothing (23 and 21 at Low). |
| J10. Levels change at once | Open. No cross-fade between a run's levels; walking, plants pop. |
| J11. Entities are the limit | One entity for each mesh of each copy is what Bevy has. 6 ms of main thread at 320 thousand on a desktop CPU; the test machines' CPUs will say more. |
| J12. Shadows from near plants only | By the rule (`shadow_pixels`); the forest floor under far trees is unshadowed. |
| J13. Rain falls through the canopy | **Done**, on the development machine; the test machines have not seen it. The crowns were in the roof test all along. It asked at one point, which under a crown that is half gaps is "leaf" or "gap", and the streaks came through chopped but as many. It now takes the share of open sky over a disc ([weather.md](weather.md)). Under the trees by the court a few streaks fall where the open court has all of them. Sponza's arcades are as dry as before. No cost shows (254 frames a second in rain at Medium). Intel's crowns are half sky, so it is thinner rain under them and not a dry place. The test machines' pictures show it on Metal and on RADV too: streaks all over the open court, almost none under the trees beside it. Both reviewers wrote that they saw no difference, having compared the pictures' mean levels, which the mist decides. Sponza's arcades are dry on RADV. The A18 Pro's reviewer reported streaks under the vaults from a camera that stands in the open court. The disc was halved (to 75 cm) so that rain comes in under a roof's edge by no more than that. Looked at again, both reviewers agree it is thinner under the trees (about half on the A18 Pro, a fifth on the BC-250). Sponza's side aisle is dry on both. The A18 Pro's reviewer wrote that streaks crossed the whole aisle; the picture sent with it shows none on its floor, its vault or its wall, only in the court between the columns. |
| J14. The demo quit on the Iris Xe at High | Once: 6 frames a second, four stalls, one frame of 347 ms, then gone with no line in the log. Not reproduced: the same path (Low, Medium, High at "The ruins") held on the same machine in a later run (22, 16 and 10 frames a second, exit code 0). So did a fresh start at High. Left open as one occurrence. |
| J15. What the demo starts at | Measured (12 December), and it is not the plants. On the A18 Pro and the Iris Xe the frame goes to pixels. A quarter of them (FSR 1 at Performance) is worth 37 to 38% in the jungle and 72 to 76% in Sponza. Sun shadows off is worth 12 to 27%, ambient occlusion off 12 to 16%, and all three together about double. Sponza, with no plants, is the slower scene on both at the same settings (18 against 23 on the A18 Pro, 15 against 22 on the Iris Xe). The main thread is 2 to 5 ms throughout. So Low is the right scatter detail there and no scatter detail is the answer. What those GPUs want is fewer pixels, which is the upscaler row of "Hardware-recommended presets" (release blockers). It is to be set from a measurement on the machine and not from the kind of GPU. The BC-250 is the other way: 91 frames a second at Low, where shadows are the largest single cost and pixels the smallest; it should start at Medium. Two things in the numbers are not understood. On the RTX 3050 Ti under DX12 a quarter of the pixels changes nothing (39.5 to 38.7), which is not a frame bound by pixels or by the main thread as measured. And the Iris Xe with all three off has 26 stalled frames where the base has none. |
| J16. GPU memory after a visit to the Classroom | 483 MiB more on the A18 Pro on coming back (2,952 to 3,435); half a gigabyte less on the Iris Xe. The same fault as W28. |
| J17. A scene starts on another lens than its first camera | Found 12 December from the test machines' numbers. Jungle Ruins starts in Fly at "The ruins" with the scene's 50 degrees, and the camera of that name is 37. The rule draws 12,903 copies through the one and 16,169 through the other, which read as the rule depending on what a session had done before. It does not. `state` and `measure` now carry `view` (position, heading, field of view, mode). Whether a scene should start on its first camera's lens is open. |
| J18. Plants come and go with where one looks | Open. **Seen in a window** (12 December): plants appear and disappear with the look direction and the position. Not reproduced or measured; the test machines' pictures were taken standing still. Set aside for a later pass on the whole scene. |
| J19. Walking makes the machine stall | Open. **Seen in a window** (12 December), on an RTX 4090: the frame stalls while walking. The rule chooses again what is drawn as the view moves, and each copy drawn is an entity (J11); what the stall is made of has not been measured. Set aside with J18. |

## Sponza: set aside until Jungle Ruins has had its first pass

Decided 11 December: Jungle Ruins comes first; these are picked up after it.
Each is what the test machines reported on its own GPUs, or what is still unbuilt.

| Issue | State |
| --- | --- |
| S1. The flood breaks into shards | Plays on every machine (NVIDIA under Vulkan and DX12, Iris Xe, RADV, Metal) with no stalls and no leak. On the 8 cm cut the test machines have, it reads as a surge for the first second of a pass and as white shards and detached sheets for the rest. It passes through the columns (no collision was baked). The RTX 3050 Ti's reviewer does not see it come through the doorway. A second cut went to the test machines on 12 December (each frame reduced by edge collapse to a quarter of its triangles, positions left where they were, 254 MB). The verdicts differ. On the RTX 3050 Ti it is the first version that reads as one body of water. On the A18 Pro it is the same chips with smoother edges. On the BC-250 it is better geometry and no better as water (faceted, no sheen, and no mirror on the reduced pack). So the cut is no longer the main fault: the material is, up close. Not the hosted cut yet. **The material was reworked on 12 December** ([water.md](water.md), "White water"), because it looked like milk. Foam had been wherever the water was fast, which in a burst is 70 to 96% of it. Foam is now where the surface is broken and fast, in patches with clear water between. A decoded frame's normals are smoothed, which takes most of the crumpled look off the smaller cut. On the development machine both cuts read as churning water, at no cost in frame rate. Not seen by the test machines. Still wrong: a deep mound of clear water in the sun is grey-green and not dark; detached flaps of the mesh are still flaps; it still goes through the columns. The test machines on it (A18 Pro and BC-250; the RTX 3050 Ti has not reported): settled, it reads as water on both, tinted and partly clear with white in patches. In the burst, close up, the A18 Pro's reviewer still sees a white mass and the BC-250's still calls it milky. Their pictures match the development machine's: what is left is the mound of clear water in the sun, which is grey-green and opaque to the eye. The long frame on a mesh swap (S2) is unchanged: 56 ms on the A18 Pro, 13 on the BC-250. |
| S2. A long frame when the flood's mesh is replaced | `main_max_ms` 58 on the Iris Xe and 59 on the A18 Pro, once a pass at least; 10 on the RTX 3050 Ti. The new mesh is inserted on the main thread in one go. With the edge-collapse cut it is 89 on the A18 Pro (worse) and 11.5 on the BC-250. |
| S3. The flood's cut is not hosted | Put into the pack by hand; elsewhere "not installed", and that line now names the place the file goes and says that nothing downloads it. It still does not say how large the file is. It also reads its whole file into memory. |
| S4. No sign that a layer or the weather is changing | Done, not yet seen by the test machines: the Flood button says "(loading)" while its file is read, as file layers do, and the Weather row says "(changing)" for the seconds a change takes. |
| S5. Flood and High water together | Two waters in one court that do not know of each other. |
| S6. High water on Metal | Drew nothing and quit the demo: seventeen samplers against Metal's sixteen. Fixed in `f431b44` and confirmed on the A18 Pro: it draws, stays up, and costs 12% of the frame rate. Without the mirror (the pack is reduced there) it is a flat glossy sheet with a faint line at the columns. |
| S7. The knight | **Dropped** (13 December). The layer, its conversion scripts and its part of [animation.md](animation.md) are gone. A `knight` folder left in an installed Sponza is not read. |
| S8. The explosion | Not started. First try Bevy's own `FogVolume` density texture. |
| S9. Sponza at night | Its sconces and lanterns are unlit geometry: a person sees no lamps. |
| S10. Sponza by day | Flat without bounce light (the BC-250's reviewer). |
| S11. Wet surfaces barely show in Sponza | "No sheen at all" on the RTX 3050 Ti and the Iris Xe, a slight one on RADV. |
| S12. Rain from above reads as an overlay | Streaks on spheres, not drops in space. Lightning is not a bolt. Drizzle is hard to tell from overcast. |

## Release blockers

| Item | State |
| --- | --- |
| Licence texts of the Rust crates | `THIRD_PARTY_LICENSES.md` names the licences of about 620 crates; their texts are not collected into the package. `cargo-about` or similar. Needed before a public release. |
| DLSS licence gate | A public release that carries the DLSS runtimes needs NVIDIA's developer licence accepted and the application registered (`shipping.md`). |
| SVGF patent note | Open decision before a release (`solari-denoising.md`). |
| HBAO patent note | Open decision, US 8,878,849 B2 (`bistro.md`, "HBAO"). |
| macOS notarisation | The bundle is signed ad hoc. Notarisation needs a Developer ID identity; the process is documented in `shipping.md` and has not been run. |
| Pack hosting | The packs are local git repositories; none is published. The Bistro's prepared files (1.9 GB, `BistroExterior.bin` alone 180 MB) need a host the manifest can name, as Sponza's are downloaded from Intel. Until then the Bistro is installed by hand. |
| Intel's licence wording | The Sponza archives carry "For personal use and educational use. Limited commercial use for marketing and print purposes" above the CC BY 4.0 text. The pack downloads them from Intel and redistributes nothing; whether a hosted prepared or reduced copy may be redistributed has to be read before one is. |
| The package | Not rebuilt since the scenes became packs: what it contains, its size and its names (`dist/Bistro`) are those of the old product. |
| Hardware-recommended presets | Deferred on 2026-12-06. Requires a per-GPU default-benchmark table with one upscaler row per GPU. |

## Open defects and limits

| Area | State and evidence |
| --- | --- |
| Sky light under cloud | Bevy's atmosphere knows no cloud. Under the weather's closed sky the sky's light is a clear sky's, tinted white on average, and a glossy surface that mirrors the sky overhead mirrors it blue (CHALLENGES.md, W32). The most visible fault in the weather. |
| Sponza by day | Flat: raster lighting has no bounce light, and the scene is all stone lit by one sun. The BC-250's reviewer rates it "borderline". Needs baked indirect light for the pack (an irradiance volume). |
| Classroom by day | The same reviewer: "not final": hard blind shadows, weak fill, unlit pendants. |
| GPU memory after scene changes | Not all of it comes back: the Classroom at 1,452 MiB as it starts and 2,136 after three visits to Sponza (W28). Not traced. |
| Iris Xe on DX12 | The demo quits at start in a compute pipeline of Bevy's (W24). Vulkan on the same GPU runs. The upscalers' GPU tests that make their renderer as an application does quit the same way there, at `mesh preprocessing (late GPU occlusion culling)`, "The parameter is incorrect (0x80070057)". 10 of 23 fail since those tests became ten (they were four), 12 December. |
| Offscreen on an RTX 3050 Ti | Stalled in `queue.submit` with the CPU held two frames behind the GPU; four frames cures it and why is not known (W29). |
| Sponza's candles | Lose the device on a 4 GB GPU and an Iris Xe; not offered there (W30). |
| Solari on the A18 Pro | Lights with the sun only: no lamp light, no bounced or sky light in shade, with any denoiser. Vulkan is correct. Present in every Mac picture since Solari first ran there (`solari-denoising.md`, "Per machine"). |
| Solari cost | With a denoiser, packaged build and the player's benchmark: 38.5 FPS on the RX 6850M XT (SVGF, FSR 3.1 Quality), 40.7 on the RTX 3050 Ti (DLSS RR Performance), 6.9 on the A18 Pro (SVGF and MetalFX Performance). `solari-denoising.md`, "What is left". |
| Street cubemap and frame pacing | Retaking the cubemap through the tour's dusk produces bursts of frames that take twice as long: 36 FPS against 64 on the RX 6850M XT, 7 against 15 on the A18 Pro, 6% off the average. Cheaper capture faces or fewer retakes are the options. |
| DX12 CPU recording | wgpu's DX12 backend records a frame in about three times the CPU time of Vulkan (8.0 against 2.6 ms on the RTX 3050 Ti). Without vsync DX12 is 18% behind on the RTX 3050 Ti and 8% behind on the Iris Xe; the RX 6850M XT absorbs it. Not investigated further. |
| Outdoor reflections | One cubemap taken on the square: correct in direction, approximate in position. Parallax correction or more probes along the streets would fix the position. |
| Water in glass | Not drawn: blended surfaces behind glass, Bevy issue 8742. Liquids do not refract; the meshes have no thickness. |
| Clouds | Sky only by default: no effect on the scene's light. Cloud shade (opt-in, off by default) dims the whole scene at once, with no shadow edge, and is not part of the sky light. Under a cloud, shadows get fainter rather than softer. |
| CORTAO debug views under an upscaler | `BISTRO_CORTAO_VIEW=ao` and `bent` cover only the top-left render-resolution part of the window while an upscaler runs; the rest shows the picture. Found 2026-12-07 on the RTX 4090 with FSR 3.1 Quality. The occlusion that reaches the lighting is not affected; only the debug composite is. |
| Winding against normals (asset) | 100,503 triangles of `BistroExterior.gltf` are wound against their own vertex normals, half of them on `Foliage_Leaves` (79,539 of 157,885), most of the rest on hedge cards, trunks and black metal. On the double-sided leaves Bevy then flips the normal of a card seen from its authored front. Rewinding them all at load made no measurable difference to the flicker of the Archway tree (temporal deviation 0.40 against 0.40 under TAA, 0.85 against 0.86 under FSR 3.1) and was not kept. The electrical boxes, which looked like the same defect, had rotated normals instead (fixed 2026-12-07, `assets/bistro/ATTRIBUTION.md`). |
| Material values (asset) | The scene's Specular maps are constants (`bistro.md`, "Material handling"); the demo gives each material a typical roughness and metalness for its kind (2026-12-07). The values each material had in the engine the scene was made in are lost. In testing: compared so far by eye at Le Paris Club, in the dining room and at dusk on the RTX 4090; not yet against the published renderings view by view. |
| Parallax and tessellation | The asset has no height or displacement maps (base colour, normal, specular and emissive only), and Bevy has no tessellation stage. Bevy's parallax mapping needs a depth map per material; none can be made from what the scene ships without inventing it. |
| Upscaler flicker on foliage | Most of what the upscalers showed was the street cubemap's hot spots (fixed 2026-12-07, `bistro.md`, "What the street reflects"). What remains is on the distant tree. Still, at 4K in the Archway view (RTX 4090), the mean temporal deviation is 0.29 for native TAA, 0.42 for DLSS, 0.44 for FSR 3.1, 0.81 for XeSS and 0.84 for FSR 1 (0.39, 0.61, 0.86, 1.35 and 1.85 before; 0-255 luminance). It sits on alpha-tested leaves. A less negative mip bias changed little. On the green door behind the tree: 0.23 TAA, 0.31 DLSS, 0.42 XeSS, 0.57 FSR 3.1, 0.66 FSR 1 (0.54, 0.76, 1.64, 1.54 and 2.49 before the cubemap fix), left on the thin bright edges of the jambs and the sill. |
| Foliage translucency | Off by default and not part of the benchmark or the reference scene. With it on (diffuse transmission 0.6 on leaves, plants and curtains), the leaves' brightness depends on the light behind them. It does not hold steady across the AO techniques and lighting conditions, so it cannot be tuned against them. Needs its own tuning pass before it can return to the default scene. |
| Mirrors | No primary surface replacement for DLSS Ray Reconstruction or the MetalFX denoiser. |
| Upstream limits | No Solari on DX12 (wgpu lacks `BUFFER_BINDING_ARRAY` there). No leaf shadows under Solari (no alpha test for rays); `masked_block_rays` is the solid-card alternative. |
| Iris Xe DX12 | 21.1 FPS against 22.6 on Vulkan after the 2026-12-05 fixes. The difference is GPU time: opaque pass 19.4 ms on DX12 against 16.7 on Vulkan, prepass 6.6 against 5.8. Vulkan remains the launcher's default. |
| Discrete GPU presentation | Both discrete GPUs present to the panel through the Intel GPU; the RX 6850M XT waits about 8 ms per frame for the swapchain on Vulkan. |
| FSR 4 on RDNA 2 | 60 FPS against 70 native on the RX 6850M XT, provider 4.1.2. Expected on RDNA 2; XeSS or FSR 3.1 are the better choices there. |
| VBAO on AMD DX12 | The most expensive AO there: 62.2 FPS against 71.3 with no AO and 64.2 with CACAO. Bevy's SSAO takes 1.54 ms on DX12 and 1.05 ms on Vulkan; CACAO takes 0.91 ms. |
| Mac AO cost | CORTAO costs 38% of the frame rate on the A18 Pro, VBAO 25%, CACAO 27%; the Iris Xe loses 11 to 19%. |
| Per-pass GPU timings on Apple | Not available: Apple GPUs have no timestamp queries inside passes. `BISTRO_GPU_TIMINGS` adds nothing; `cpu_phases` shows acquire wait. |
| Pharmacy sign at distance | The mip fix is verified up close only; no view from across the square has been captured. |
| CORTAO hedge excess | At slope compensation 2, hedges stay 2 to 9% too dark. A depth-flatness variant brought them within 1% but lightened walls, doorways and trees by 2 to 4%; the total difference did not improve. The experiment is not in the tree. |
| DLSS multi frame generation | Wired through NGX's count and index parameters; multipliers up to x4 are allowed, only x2 has been measured. x3 and x4 are untested. |
| DLSS Ray Reconstruction | Runs on the RTX 3050 Ti (Vulkan, slow). Quality and cost on an RTX 4090 are not measured. |
| FSR 4 provider on Intel | On DX12 AMD's loader offers only the 3.1.6 provider for the FSR 4 name; the integration refuses it and FSR 4 is reported unavailable. |
| Intel driver rebind | Windows Update reinstalled the ASUS 31.0.101.3962 driver once; `-RemoveOlder` left Intel's 32.x best-ranked on 2026-12-05. XeSS reports `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER` if it returns. |
| Intel DX12 hang on 32.x | Did not reproduce on 2026-12-05 across FSR 3.1, CACAO, both together and the full scene. The compatibility gate is opt-in: `BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS=1`. The System log has `igfxn` 4101 entries to watch. |
| D3D12 debug layer | Graphics Tools was installed on 2026-12-05, so DX12 dev builds load the debug layer: 30 instead of 72 FPS on the RX 6850M XT. Release and `dist` builds are unaffected; `WGPU_VALIDATION=0` restores dev timings. |
| Bevy patch maintenance | `patches/bevy_render*` pin 0.20.1 and carry the bindless slab fix. Report upstream (slab size against the D3D12 sampler heap) and drop the patch when Bevy fixes it. `patches/bevy_pbr` pins 0.20.1 for the transmission depth read under a resolution override (2026-12-07); report upstream with the contact-shadow march, which has the same fault. |

## Verification gaps

These are known not to have been exercised, separate from the defects above.

- Weather has been seen on NVIDIA under Vulkan and DX12, Iris Xe, RADV and
  Metal. The roof test works in Sponza on all of them and not under Jungle
  Ruins' trees on any (J13).
- The Range has run on the RTX 4090 under Vulkan, offscreen, and nowhere
  else; nobody has looked at it in a window.
- Nobody has watched Jungle Ruins while walking through it: the test machines moved
  the camera in stills, so whether frames hitch as cells come in, and how
  plants look as their level changes, is known from the development machine only.
- The Iris Xe has no walk and no Ultra measured; nothing has Ultra but
  the BC-250 and the RTX 4090.
- Water and Sponza's Flood have been seen on the RTX 4090 under Vulkan only.
- Nobody has changed the weather or switched a layer with the mouse on a
  machine other than the development machine's: the test machines drive the demo through the dev
  API.
- A window that is hidden or minimised while the demo runs (the case the
  sky light's second fix is for, W26) has been tested by a window opening,
  which is the same mechanism, and not by hiding one.
- The weather's look upwards for shelter costs a CPU ray four times a
  second; it shows no stall on the RTX 4090's host and has not been measured
  on a slower CPU.
- The test suite was not run on the Iris Xe after the last changes; it had
  passed there before them.
- `cargo test --workspace --no-run` compiled every test on 2026-12-06; the
  tests themselves were not executed. The protocol is in `CONTRIBUTING.md`,
  "Commands"; the GPU tests run serially with `WGPU_ADAPTER_NAME` set.
- `scripts/fetch_vendor_sdks.ps1` was tested end to end against local copies
  (download, extraction, both hash checks, a damaged file refused). The
  addresses and hashes were compared with the vendors' listings; nothing was
  downloaded from the vendors in that test.
- `scripts/fetch_bistro.ps1` was not run after it stopped copying the `pisa_*`
  maps and writing `ATTRIBUTION.md`.
- The Windows zip was not started after extraction. Its executable has the
  same hash as the benchmarked one.
- The duplicate-door, street-reflection, door-light and drinks fixes were
  inspected on the RX 6850M XT only; the other three GPUs ran the benchmark
  with them without errors.
- Only the dining room's second copy of the building was removed. No search for
  other duplicated pieces in the two scene files was made.
- After the last code change (translucency off under Solari), only the demo's
  tests and one benchmark on the RX 6850M XT were run again.
- One Mac run with `BISTRO_NO_PRACTICAL_LIGHTS=1` under Solari never finished
  loading and was stopped by the watchdog. Not investigated.
- The CORTAO measurement table in `docs/cortao.md` is from the morning runs
  (Terrace hedge 0.929 at slope 2). The evening runs gave 0.908 for that
  hedge; the table was not redone.
- The benchmark average fell from 95.7 to 83.7 FPS on the RX 6850M XT (Vulkan)
  over the day's fidelity work. Only the street cubemap's 6% share was
  measured on its own.
- The 0.1.0 package was built and hash-checked on 2026-12-06 (2.28 GB); the
  packaged executable was not started.

## Platform work

### RTX 4090: DLSS 5

Not started. State on 2026-12-06: DLSS here is Super Resolution, Frame
Generation and Ray Reconstruction from SDK 310.9.16 through the NGX binding in
`crates/bevy_upscalers/src/dlss/`. DLSS 5 (neural rendering) shipped in its
first game in autumn 2026 through Streamline; RTX 50 was the launch hardware
and RTX 40 support was announced. No public DLSS 5 SDK was found on 2026-12-06.
Whether the 4090's driver exposes it is unknown.

Checked again on 2026-12-09, from public sources only:

- DLSS 5 is not a newer DLSS Super Resolution. NVIDIA describes it as a
  neural rendering pass at the end of the frame ("3D-guided neural rendering",
  shown in games as "DLSS Neural Rendering") that adds lighting and material
  detail from colour, motion vectors and engine data (albedo, normals,
  lighting, masks). It combines with SR, Frame Generation and Ray
  Reconstruction rather than replacing them. Launch hardware: RTX 50;
  launch title NBA 2K27 (driver 616.64 or newer, Streamline 2.14 or newer).
- The public DLSS SDK (<https://github.com/NVIDIA/DLSS>) is still at
  v310.9.16, the tag pinned here; it has no DLSS 5 feature.
- The public Streamline SDK is at 2.14.16. A developer-forum report says the
  2.14.1 package declares `kFeatureDLSS_NR = 1004` (`sl.dlss_nr`) but ships no
  plugin, header or integration guide for it. NVIDIA's developer pages offer a
  sign-up, not a download. Access appears to go through NVIDIA directly.
- So nothing in this repository can be upgraded to DLSS 5 today: the vendored
  SDK is the latest public one, and the feature is not in it.

Scope, once an SDK exists:

- A separate technique, `UpscalerTechnique::Dlss5` or its own switch if it
  replaces frame generation rather than upscaling. No substitution for DLSS 4.5
  in either direction.
- A separate cargo feature only if the binding differs. If DLSS 5 is an NGX
  feature, the existing binding gains a capability query, a create call and an
  evaluate call. If it is Streamline only, Streamline has to be brought in. It
  wraps the device and swapchain, so it needs manual hooking with the raw
  Vulkan and DX12 handles from `wgpu-hal`, where the frame-generation swapchain
  work already reaches them (`crates/bevy_upscalers/src/present`). That is the
  larger piece and needs sizing before it starts.
- Inputs are unknown until the SDK is read. The camera already produces colour,
  depth, motion vectors and jitter for DLSS SR, and the deferred G-buffer guides
  (albedo, normals, roughness) that Ray Reconstruction takes. Anything further
  belongs in `crates/bevy_upscalers/src/inputs.rs`.
- Availability from the runtime, never from a GPU name. A new name in
  `RenderTarget::LOCKABLE` (`dlss5`) and a row in the menus where the runtime
  reports support.
- Acceptance: tests, package, default benchmark with it on and off, screenshots
  at the Bookshop and Courtyard cameras by day and night, and a row in the
  perf baseline matrix.

### RTX 4090: HBAO+

A DX12-only opt-in target; licence and notices are cleared. Nothing is built or
linked. The public HBAO algorithm is a separate target
(`AoTechnique::Hbao`, WGSL, every GPU and API).

Findings on 2026-12-06, from NVIDIA's repository and documentation, not from a
build:

- HBAO+ 4.0 (2018) is public at `NVIDIAGameWorks/HBAOPlus`, last changed in
  2021, under the "Nvidia Source Code License (1-Way Commercial)":
  redistribution under the same licence with its notices. No logo requirement
  and no patent grant were found.
- Direct3D 11 and Direct3D 12 only, feature level 11_0; no Vulkan, no Metal.
- A DLL with a C interface: `GFSDK_SSAO_D3D12.win64.dll`, header
  `GFSDK_SSAO.h`. On DX12, `GFSDK_SSAO_CreateContext_D3D12(device, node mask,
  descriptor heaps, &context)`; the caller reserves 60 CBV/SRV/UAV descriptors
  and 40 RTV descriptors. `context->RenderAO(queue, command list, input data,
  parameters, output, render mask)`; also `PreCreateRTs` and `Release`. Input is
  depth as a shader resource with the projection matrix, optionally view-space
  normals. Defaults: radius 1.0, bias 0.1, power exponent 2.0, 4 steps, blur
  radius 4, blur sharpness 16.
- No successor is named; for ray-traced pipelines NVIDIA's maintained route is
  the occlusion denoisers of NRD.

Scope:

- A hand-written FFI module for `GFSDK_SSAO.h`, in the manner of the NGX
  binding, behind a cargo feature of its own (`hbao_plus`), off by default,
  Windows DX12 only. The DLL loads at run time; without it the target is not
  listed.
- Device access: the raw `ID3D12Device`, queue and command list from
  `wgpu-hal`, where the DX12 upscalers and the frame-generation swapchain
  already reach them. HBAO+ gets its own descriptor heaps.
- Input and output: Bevy's depth prepass as the depth input. Bevy uses reverse
  Z with an infinite far plane; the header defines a hardware-depth mode with
  the projection matrix and a view-depth mode, so a conversion pass may be
  needed. The normal prepass is the optional normals. Output goes through the
  AO bridge (`crates/bevy_render_targets/src/ao.rs`).
- `AoTechnique::HbaoPlus`, labelled "HBAO+", listed where DX12 is the API and
  the DLL has created a context, on any vendor's GPU, with the runtime's answer
  as the reason otherwise. `BISTRO_AO=hbao_plus`; a lock name in
  `RenderTarget::LOCKABLE`; radius, bias, power exponent and blur as rows.
- Acceptance: tests, the package with the DLL, the default benchmark on DX12,
  pictures next to HBAO, CACAO and CORTAO, and a comparison with the ray-traced
  reference (only run on Vulkan; on DX12 it is two runs compared as pictures).

### BC-250: Linux

An AMD APU board (Zen 2 cores, RDNA 2 class GPU, 16 GB of GDDR6 shared between
CPU and GPU) run as a DIY Steam machine. It is the first Linux target and the
first unified-memory target apart from the Mac.

Unknown until the machine is available: distribution and Mesa version, whether
RADV exposes ray queries (Solari needs them), and how memory is split between
system and video memory (a firmware setting on these boards; the Bistro scene
takes about 3 GB of process memory on Windows).

Expected behaviour:

| Part | Expectation |
| --- | --- |
| Build | The default features compile on Linux; the Windows-only paths (XeSS, DLSS, FSR 4) are `cfg`-gated. `cargo xtask dist` builds the same binaries there; the vendor-DLL step is Windows only. Untested. |
| Graphics API | Vulkan only; the launcher should list Vulkan alone, as it lists Metal alone on the Mac. |
| CORTAO, VBAO, CACAO, clouds, FSR 1 | WGSL; expected to run. |
| FSR 3.1 | The WGSL passes used on the Mac are the path; the native FidelityFX build is Windows today. Which one the Linux build takes is unconfirmed. |
| FSR 4, XeSS | Windows-only runtimes (FSR 4: DX12; XeSS: DX12 and Vulkan); Intel and AMD ship none for Linux. Not listed. |
| DLSS | NVIDIA only; not listed. |
| Frame generation | Bound to the Windows swapchain work; expected unavailable, unconfirmed. |
| Solari | Runs if RADV exposes ray queries and the binding-array features on this GPU; otherwise no Lighting row. Watch memory with 16 GB shared. |
| Release | No scripts in a release, as on the other platforms. |

Acceptance: build and tests, a manual run of the demo to confirm the menus
list what is expected, the default benchmark, the package, then Solari and its
denoiser if ray queries are present. One row each in the perf baseline matrix
and `support_matrix.md`.

## Bevy 0.20 feature review

Requested 2026-12-06. Nothing here is started. The list covers everything
rendering-related in the [Bevy 0.20 release
notes](https://bevy.org/news/bevy-0-20/), including passing mentions.

| Feature | In the workspace today | Open question |
| --- | --- | --- |
| **Solari** | Done 2026-12-06: `RenderFeatures::lighting` and the demo's `L` key. Runs on the RX 6850M XT, RTX 3050 Ti and A18 Pro; not on DX12 or the Iris Xe. | Denoiser (done: SVGF, DLSS RR, MetalFX); point and spot lights once Bevy has them (PR 25913), then drop the raised lamp emission; alpha-tested rays for leaves; DX12 when wgpu has buffer arrays; quality knobs (`primary_di_samples`, `max_bounces`, world cache). |
| **Denoising for Solari** | SVGF, DLSS Ray Reconstruction and the MetalFX denoised scaler are implemented. | MetalFX Ray Reconstruction on the Mac; whether the DLSS SDK needs an update when `dlss_wgpu` moves. |
| **Mesh shaders** | Not used. | Whether a mesh-shader path (meshlets through meshoptimizer) is in scope; support on the three GPUs. |
| **WESL shaders** | CORTAO, the upscalers and the AO passes are plain `.wgsl`; the clouds are `.wesl`. | Whether to move the workspace's shaders to WESL (imports instead of copied structs). |
| **Texture compression** (`CompressedImageSaver`, `ctt`) | `bistro_texprep` prepares the Bistro textures. | Comparison with `bistro_texprep` (quality, size, load time, normal maps) and whether to replace it. |
| **Per-column change ticks**, **weak system ordering** | Not used by the workspace's own components and systems. | Whether the extract and prepare systems of `bevy_render_targets` and `bevy_upscalers` gain from either. |
| **Sprite materials**, **2D extended materials** | Not relevant to the 3D targets. | Whether anything in the launcher or the HUD depends on the old sprite path. |
| **Pan-orbit camera** | Static, Walk and Fly. | An orbit mode for inspecting AO up close. |
| **UI: elliptical BorderRadius, FixedNode, InlineBox** | Plain nodes. | Optional polish. |
| **HDR display output** | Not present; announced as next, not in 0.20. | Watch; the upscalers' HDR paths would need it. |

## Completed (record)

- **Shake and noise pass** (2026-12-07, RTX 4090, 4K): CORTAO's seed follows
  the frame counter (a clock-based seed changed every second frame at 120
  FPS). CORTAO and CACAO trace every pixel in the demo. FSR 1's anti-aliasing
  takes the camera jitter out. Cloud shade and foliage translucency are off
  by default. Under an upscaler, glass shows the room behind it again
  (`patches/bevy_pbr`). So do frosted glass and contact shadows, which Bevy
  marched over the wrong part of the depth buffer (measured against TAA over
  27 views, inside and out, day, dusk and night). Street reflections keep
  their world direction (Bevy bent them by the probe box's size, which
  magnified the door glass about tenfold). Strict vsync by default (relaxed
  vsync tore on every frame over the refresh). Materials get a roughness and
  metalness by kind.
  The street cubemap follows the view's resolution (2048 a face at 4K, the
  **Reflection resolution** slider, 256 before), and its filtered maps are
  read trilinear (the demo's default sampler was nearest, which gave the
  blocks in glass hard edges). The HUD shows the camera and sun in the form the
  `BISTRO_CAMERA_*` and `BISTRO_SUN_*` switches take. The street cubemap's texels are held under a ceiling, so the
  sun's reflections in it no longer come back as glints on every bumpy
  surface (the "metallic" street, and most of the flicker that went away with
  the sun's shadows). The electrical boxes' normals and tangents are rebuilt in
  `BistroExterior.bin` by `scripts/prepare_bistro.js` (under CORTAO the box
  by the bakery went from 0.76 of its brightness without AO to 0.88, against
  0.90 for VBAO and 0.93 for CACAO).
- **CORTAO** (2026-12-06): half-resolution tracing with a guided rebuild,
  `Cortao::strength`, one mip-chain texture, a sampling-spiral table, and a
  ray-traced AO reference in the demo (`BISTRO_AO_REFERENCE=1`). Accuracy and
  cost measured in `docs/cortao.md`; the demo uses slope compensation 2, and
  CORTAO is the default AO.
- **Solari** (2026-12-06): the `lighting` target, three denoisers, ReSTIR off by
  default, the `L` key and Lighting rows. `solari-denoising.md`.
- **Render target policy** (2026-12-06): `RenderTargetPolicy`,
  `BEVY_RENDER_TARGETS_LOCK`, the launcher's `[env]` table and the demo's
  `--lock`.
- **AO techniques**: CACAO port, HBAO port, the ambient-only bridge, the AO
  settings menus, and the reference pass that leaves are counted in.
- **Bistro fidelity pass** (two rounds, 2026-12-06): lamp glass, translucency,
  glass transmission, dining-room reflection probes, auto exposure, metalness,
  contact shadows, string lights, bloom, window glass, and the second copy of
  the building removed. Details and comparisons in `bistro.md`.
- **Scene and sky**: volumetric clouds that dim the sun, day/night swap, the
  street-reflections cubemap, the door-light probe, opaque liquids, and the
  sun/sky colour fix.
- **Upscalers**: XeSS on Vulkan, FSR 1 (WGSL TAA/EASU/RCAS), MetalFX temporal
  scaler, history reset on cuts, UI protection under frame generation, and no
  silent fallbacks.
- **DX12 fixes**: bindless material slab size (patched `bevy_render`),
  command-allocator exhaustion in frame generation (patched `wgpu-hal`),
  staging-buffer churn on the Iris Xe, and direct drawing of glass on Intel
  DX12.
- **Frame generation**: present-thread pacing, separate command submission,
  macOS surface and exit fixes, screenshots with frame generation on, and a
  device-loss panic fixed.
- **Tests and tooling**: the workspace test suite, the pipeline-cache settle
  helper, COM lifetime fix, `bench_matrix.ps1`, per-pass GPU timings,
  `cpu_phases`, the `trace` build, and in-engine benchmark screenshots.
- **Release**: `cargo xtask dist` with the `dist` profile, the reusable
  launcher, `game.log`, the player benchmark, macOS bundle and signing path,
  and 0.1.0 packages built for testing on 2026-12-06.
- **Apple Silicon**: release build, tests, all AO techniques, FSR 3.1 and the
  launcher validated on an A18 Pro (macOS 27.0.1).
- **Upscaler shortlist closed** (2026-12-05): XeSS Vulkan, FSR 1, MetalFX and
  history resets are in; Arm ASR, Snapdragon GSR, FSR 2.2, GTAO and XeGTAO are
  out of scope.

## Where the facts are

| For | Read |
| --- | --- |
| Targets and where they run | [`targets.md`](targets.md), [`support_matrix.md`](support_matrix.md) |
| Each technique | [`cortao.md`](cortao.md), [`cacao.md`](cacao.md), [`hbao.md`](hbao.md), [`fsr1.md`](fsr1.md), [`fsr31.md`](fsr31.md), [`dlss.md`](dlss.md), [`xess.md`](xess.md), [`fsr4.md`](fsr4.md), [`metalfx.md`](metalfx.md), [`svgf.md`](svgf.md) |
| The Bistro demo | [`bistro.md`](bistro.md) |
| Numbers | [`perf-baseline-2026-12-05.md`](perf-baseline-2026-12-05.md) |
| Solari denoisers | [`solari-denoising.md`](solari-denoising.md) |
| Packaging and licences | [`shipping.md`](shipping.md), `THIRD_PARTY_LICENSES.md` |

**When a target counts as implemented.** It has a real implementation, is
selectable in the settings menus, and falls back in a defined way where it
cannot run. It has run on the hardware it is for on the documented graphics
APIs. Its licence and runtime files are in `THIRD_PARTY_LICENSES.md` and
`shipping.md`. The GPU, driver, API and date of the run are in the perf
baseline matrix. Otherwise it is a candidate, blocked, or historical.

## Documents: statements to settle

Each row is a statement that looks out of date or wrong and that the code
alone did not settle. None is changed yet.

| Document | Statement | Why it is doubted |
| --- | --- | --- |
| remaining-work.md | Effects: "no scene switches on" | The Graphics menu has lens rows and the Proving Ground has decals. |
| remaining-work.md | The package is "not rebuilt since packs" | `xtask` has `--link-packs` and a commit cites a test build. |
| remaining-work.md | BC-250: "unknown until available" | Its results are in the tables above that line. |
| remaining-work.md | J13 "Done" | J7 says the roof test "does not keep the rain out". |
| remaining-work.md | "Nothing here is started" (requested 2026-12-06) | A Solari row under it is marked done. |
| remaining-work.md | Whether frame-generation pictures of the Range exist | Two rows disagree. |
| foundation-and-benchmark.md | Section 4 "VRAM budgets", section 5 "in progress" | `gpu_memory/` is built. |
| bistro.md | "The sun is now 20,000 lux" | `cli.rs` defaults `BISTRO_SUN` to 100,000. |
| bistro.md | "Multi-frame generation is not wired in" | dlss.md says it is wired to x4 and untested. |
| capture-plan.md | Example plans use the Bistro's seven cameras | They name no scene, and a plan opens on the Proving Ground. |
| capture-plan.md | Nothing renders offscreen | `BISTRO_HEADLESS` exists. |
| gallery.md | "Not on the test machines yet" | The test machines' pictures are cited above it. |
| packs.md | "Nothing about a pack's licence is kept here" | `assets/packs/classroom` holds `LICENSE.txt`. |
| dev-api.md | `bistro.effects` has no section | The method exists in `dev_api.rs`. |
| support_matrix.md | Linux "Expected" | The README says "Validated". |
| support_matrix.md | ASSAO and XeGTAO "Skip" | targets.md says "Candidate". |
| coverage.md | "three were tried" | The list has four. |
| crates/bevy_upscalers/README.md | Limits listed as open | coverage.md says P4 to P6, P19 and P20 are patched. |
| README.md | "needs at least one feature" | No check for it was found. |
| vendor/README.md | 254 MB, and "about 250 MB" | Two sizes for one thing. |
| CONTRIBUTING.md | "one camera tour" in a code block | The benchmark outside the Bistro has no tour. |
| cacao.md | "twelve texture reads" (twice) | The shader does fourteen. |
| cacao.md | Slices and the "opposite direction" | The shader samples one direction. |
| cacao.md | "stable at half resolution" | A comment in `main.rs` says otherwise. |
| cacao.md | Vulkan "pending" | `tests/ao.rs` records a Vulkan run. |
| hbao.md | `d(raw depth)/d(distance)` | Inverted against `hbao.wgsl`. |
| cortao.md | "three passes" | It heads a table of five rows. |
| svgf.md | RX 6850M XT night figure 22.1 | solari-denoising.md gives that figure with ReSTIR off. |
| svgf.md | "confidence falls" | Reads reversed. |
| solari-denoising.md | `confidence_weight_cap` | Not in this repository. |
| fsr1.md, fsr31.md, fsr4.md | Render sizes in five table cells | One pixel under what the code gives, which rounds up (1067x600, 942x530, 534x300, 1130x636, 1130x706). |
| fsr1.md | "`upscale` runs first" in `EarlyPostProcess` | fsr4.md was wrong on the same point. |
| fsr31.md, fsr4.md, xess.md | What a quality change does to the upscaler | The code keeps it for a quality-only change and drops it for a size change. |
| fsr31.md | Motion blur and depth of field "read the wrong pixels" | Two tests in `tests/app.rs` suggest otherwise. |
| metalfx.md | `FrameGeneration` "does nothing" | `Auto` resolves to FSR 3.1. |
| dlss.md | Ray Reconstruction "not yet validated" | support_matrix.md records it on the RTX 3050 Ti. |
| xess.md | "fastest on Vulkan" | Its own tour table disagrees. |
| CHALLENGES.md | W25: Sponza "with its three layers on" | It has six now; the row is a dated record. |
| CHALLENGES.md | Part 2 "Bistro only" | W23 to W33 concern other scenes. |

Tools found out of date in the same pass, and not changed:

- `scripts/plans/*.toml` name no scene, so they capture the Proving Ground, not
  the Bistro's seven cameras.
- `bevy_render_launcher`'s window and `dist/launcher.toml` call the program
  "Bistro" and say "Graphics card"; the documents say "GPU".
