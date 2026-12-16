# GPU memory: the budget and the gate

A settings change must never crash the application or the player's GPU. A
feature that does not fit in the GPU's free memory is not offered, or is
refused with a reason. A policy lock or a GPU that lacks a feature is
reported the same way.

What happened before the gate (December 2026):

- RTX 3050 Ti, 4 GB, Vulkan, 1920x1200: switching Solari on from the
  menu quit with `OutOfMemory` and an invalid `solari_lighting_bind_group`
  (menu fuzz, group h).
- The same GPU, capture plan: XeSS context creation failed with
  `XESS_RESULT_ERROR_UNKNOWN` (-1000) with 213 MiB free; it had worked with
  601 MiB free (driver triage, XeSS memory slope).
- The same GPU, menu fuzz on the Upscaler and Upscaler quality rows: +750 MiB
  over 23 presses, up to the 3.7 GB ceiling.
- RTX 4090: a player browsing the settings hung the GPU.

Code: `crates/bevy_render_targets/src/gpu_memory/` (`mod.rs` the systems and
resources, `query.rs` the graphics API queries, `costs.rs` the table, `gate.rs`
the decision). The failures behind it are recorded in CHALLENGES W22.

## The budget

The render world reads the device's local memory twice a second and the main
world gets it as `GpuMemoryBudget { used, budget, available, source }`:

| Backend | Query | Total memory (read once) |
| --- | --- | --- |
| Vulkan | `VK_EXT_memory_budget` chained to `vkGetPhysicalDeviceMemoryProperties2`, the largest device-local heap | that heap's size |
| DirectX 12 | `IDXGIAdapter3::QueryVideoMemoryInfo`, local segment group, on the adapter | `DXGI_ADAPTER_DESC1::DedicatedVideoMemory`; an integrated GPU adds `SharedSystemMemory` (its dedicated memory is only the firmware's carve-out, 128 MB on an Iris Xe) |
| Metal | `MTLDevice.currentAllocatedSize` against `recommendedMaxWorkingSetSize` | `recommendedMaxWorkingSetSize` (shared memory) |
| GL, WebGPU, Vulkan without the extension (RADV) | none | none (Vulkan: the heap size) |

`budget` is what the driver lets this process use: the total, less what the
system and other processes hold. It moves. Where no budget is reported, there
is no `GpuMemoryBudget` resource and the gate does nothing (one log line
says so). wgpu has no safe API for any of this (CHALLENGES W22): the queries
go through `as_hal`.

Logs: one `info` line with the first reading
(`GPU memory (VK_EXT_memory_budget): 0.6 GB used of a 3.7 GB budget, 3.1 GB
available`), then a `debug` line whenever the use or the budget moves by more
than 64 MiB (`RUST_LOG=bevy_render_targets=debug`).

## What features cost

One table, `costs.rs`: each feature is a fixed part plus bytes per output
pixel (the window) and per render pixel. The render pixels are
`output / ratio²`, by the quality's ratio:
Native AA 1, Quality 1.5, Balanced 1.7, Performance 2, Ultra Performance 3.
The figures are on the high side on purpose: refusing a little early costs
less than an `OutOfMemory`.

| Feature | Fixed | Per output pixel | Per render pixel | Where the figure comes from |
| --- | --- | --- | --- | --- |
| Rasterised view | 0 | 0 | 64 B | HDR colour twice, depth, prepasses, bloom, AO, transmission copy; only its change with the render size counts |
| Solari | 256 MiB + 384 MiB once | 0 | 200 B | Measured: working set 1.5-2 GB at 4K, plus a few hundred MB for the scene's BLAS and mesh slabs. Modelled: 1.8 GiB at native 4K, 2.2 GiB with the scene |
| SVGF | 0 | 0 | 48 B | Six `Rgba16Float` textures at the render size |
| DLSS Ray Reconstruction | 96 MiB | 96 B | 20 B | Measured on the RTX 3050 Ti at 1920x1200: NGX ~160 MiB plus 20 B/px of guides; grows with the output ("hundreds of MB at 4K") |
| MetalFX denoiser | 64 MiB | 64 B | 20 B | Ray Reconstruction's guides and a scaler of the same kind |
| DLSS | 64 MiB | 40 B | 12 B | NGX feature, hundreds of MB at 4K; 12 B/render px of upscaler inputs for every temporal upscaler |
| XeSS | 96 MiB | 120 B | 12 B | Measured at 1920x1200 on the RTX 3050 Ti: failed with 213 MiB free, ran with 601 MiB; the model asks 360 MiB there |
| FSR 3.1 | 32 MiB | 32 B | 12 B | Its history, luma, lock and accumulation textures |
| FSR 4 | 128 MiB | 48 B | 12 B | FSR 3.1's textures plus the network's weights and buffers |
| MetalFX | 16 MiB | 24 B | 12 B | Apple's temporal scaler |
| FSR 1 | 0 | 8 B | 0 | One `Rgba16Float` output |
| DLSS Frame Generation | 128 MiB | 96 B | 0 | NGX optical flow and interpolation, three presenter frames |
| FSR 3.1 Frame Generation | 32 MiB | 64 B | 0 | Optical flow, the interpolated frame, presenter frames |

What switching a feature on from the demo's default (TAA at full resolution)
asks for, at the Quality preset, with the rasterised view's shrink credited
(`cargo test -p bevy_render_targets cost_table -- --nocapture` prints it):

| Setup | 3840x2160 | 1920x1200 |
| --- | --- | --- |
| Solari (with its scene) | 2222 MiB | 1079 MiB |
| Solari + SVGF | 2601 MiB | 1184 MiB |
| Solari + DLSS RR | 1987 MiB | 1083 MiB |
| DLSS | 141 MiB | 85 MiB |
| DLSS + Frame Generation | 1028 MiB | 424 MiB |
| XeSS | 806 MiB | 293 MiB |
| FSR 3.1 | 46 MiB | 35 MiB |
| FSR 3.1 + Frame Generation | 584 MiB | 208 MiB |
| FSR 4 | 268 MiB | 167 MiB |
| MetalFX | -33 MiB | 2 MiB |

## The gate

Every frame, before the capability systems (`gpu_memory::decide`), for each
camera:

1. **What runs**: what its `RenderFeatures` run with the capabilities as they
   are (the same rules as `sync_upscaler`, `effective_upscaler` and Solari's
   `sync_lighting`). **What it asks for**: the same with everything that could
   run apart from memory.
2. **The walk**: from what runs to what is asked for, one part at a time:
   Solari, its denoiser, the upscaler, the quality, frame generation. A part
   that switches something on needs `cost(after) - cost(before)`: what it
   replaces is credited (DLSS to XeSS needs their difference; Ray
   Reconstruction takes the upscaler's place). It is taken if
   `need + margin <= available - reserved`, otherwise refused. Switching
   something off is always taken. Two requests at once (start-up) share the
   room: the second sees what the first took.
3. **The menu**: every other choice a menu could make from there (each
   upscaler, each denoiser, each quality, frame generation) is priced the
   same way. One that does not fit is not offered.
4. What runs is never refused: its memory is spent.
5. **Solari is never refused or left out of a menu** on a GPU that can trace
   rays (since 16 December 2026): which lighting runs is the developer's and
   the player's choice, not the gate's. It is taken whatever is free, and its
   cost is counted, so the parts after it (its denoiser, an upscaler) are
   priced against what is left. Where it does not fit, what fails is to be
   found and fixed where it fails: the out-of-memory quit below is what that
   used to be, before textures were sized from the GPU's memory.

- **Margin**: `max(256 MiB, 10% of the budget)`, 380 MiB on a 3.7 GB budget.
- **Reserved**: what was switched on in the last 8 s, on top of the driver's
  figures, which show an SDK's context or Solari's scene a few frames to
  seconds later.
- **Hysteresis**: a refused change needs 64 MiB more room before it is
  offered again, so that a figure that wobbles does not flip it.

A refused target is locked like a `RenderTargetPolicy` lock, but only where
nothing else stands in its way (a GPU that cannot run it keeps its own
reason). The capabilities drop it. `UpscalerReasons`, `LightingReasons` and
`SolariDenoiserReasons` carry the reason. A camera that asks for it runs
without it (no stand-in), and a menu does not list it. The reason reads
`needs about 1.6 GB of GPU memory; 0.4 GB free`, free meaning beyond the
margin. A quality cannot be locked. A refused quality holds the camera at the
quality it runs at (`GpuMemoryGate::held_quality`, read by `sync_upscaler`).
`GpuMemoryGate::quality_reason` tells a menu not to offer it. When memory
frees up the lock goes and the change is taken.

Logs, once per change of state:

- `WARN GPU memory: XeSS refused: needs about 0.3 GB of GPU memory; 0.1 GB free`
  (a camera asks for it),
- `INFO GPU memory: SVGF not offered: needs about 0.1 GB of GPU memory; 0.0 GB free`
  (a menu could choose it),
- `INFO GPU memory: XeSS fits again (0.6 GB free)`.

### Settings

`GpuMemoryGateSettings` (insert it before `RenderExtrasPlugin`): `enabled`,
`margin_min`, `margin_fraction`, `settle`, `hysteresis`.
`BEVY_RENDER_TARGETS_MEMORY_GATE=off` turns the gate off, to reproduce a
failure.

`BEVY_RENDER_TARGETS_GPU_MEMORY=4G` (or `8GB`, `512M`, a number of MiB) holds
the device to that much: its total and its budget read as no more than that,
so the gate, the Solari rule and the texture limit act as on such a GPU. A
smoke check on a large GPU; the figures that count come from the small GPUs
themselves.

## What the memory goes to

With the budget the render world adds up its images and meshes from their
descriptors (the bytes they need, not what the allocator rounded them to), and
the main world gets `GpuMemoryUse { images, image_count, meshes, mesh_count }`.
The rest of `used` is render targets, shadow maps, the probe, Solari's scene
and the driver's own. A benchmark line, a capture plan's line and the dev
API's report carry all of it as `gpu_memory_mib`: `used`, `budget`,
`available`, `source`, `images`, `meshes` (the meshes' own data),
`mesh_buffers` and `mesh_slabs` (the buffers Bevy's mesh allocator holds
them in, used or not: a slab grows, never shrinks, and goes only when
empty), `rest`, `image_count`, `mesh_count`, `mesh_vertices` (every mesh's
vertices on the GPU, which shows what welding took off) and `texture_limit`.

Measured on an RTX 4090 before this work (alpha-0.2.0, default settings):

| MiB | Dragon Graveyard | Beach House |
| --- | ---: | ---: |
| Total | 3,514 | 8,966 |
| Engine and menu | 893 | 893 |
| Scene textures | 1,920 | about 7,300 |
| Terrain textures | 112 | 448 |
| Meshes | 530 | 113 |
| Shadows, probe, water, the rest | about 60 | about 210 |

## A scene's textures

A scene's textures are most of its memory, and Bevy uploads a PNG or a JPEG as
one level of four channels at its authored size. `bevy_textures::loading`
prepares each texture the demo loads for the GPU alone
(`RenderAssetUsages::RENDER_WORLD`) while it loads, on the loading threads,
before the GPU first gets it:

- **Every mip level.** Given afterwards (as `dress.rs` did) they came too late
  for a texture the render world had already taken, which then stayed one
  level and shimmered.
- **No larger than the texture limit.** The levels over it are left out. Each
  scene is given its own limit when it loads, from what is free then and what
  its own textures need (`gpu_memory::scene_fit`, since 16 December 2026), so
  that no GPU is named and no size of memory is a step:

  1. Before any of its files is asked for, every texture the pack's glTF
     files and manifest name is counted from its header (`figures`): its size,
     and how the GPU holds it (four channels, two for a normal map, blocks for
     a prepared texture). A sealed pack's index keeps the sizes, so nothing is
     decrypted for them; a pack sealed before that has its images read whole
     the first time (4 to 12 s for Atompunk Factory), and what was read is
     kept in `.figures` beside it, as long as the pack's file is the same.
  2. The room is the budget (the driver's figure; where the driver gives
     none, the device's memory, and what wgpu's allocator has reserved as what
     is in use), less what is in use and stays (the scene being left is taken
     off), less the new scene's meshes as its files hold them, less the
     gate's margin. Until the scene is up and measured, its textures may take
     half of it: the meshes made in code and the render targets sized to the
     scene are not in its files.
  3. The largest limit under which they fit is set (`brt_texels::fit`, which
     counts the levels as the loader keeps them): as authored where they fit.
  4. **Streamed** (`gpu_memory::streaming`, the default since 16 December
     2026): every texture first loads at 256 (a few tens of megabytes for a
     whole scene, so no first load runs any GPU out of memory), and once the
     scene's files are in and its meshes placed, each texture is given the
     size its nearest use on screen needs, within the room:
     - a mesh's bounds, seen from the camera that draws to the window, take a
       side in pixels at their nearest point; a texture is wanted at the next
       power of two over the largest of its meshes', never over its authored
       size; one no mesh is seen reading (a material of another kind) is wanted
       as authored;
     - the room is the budget, less what is in use that is not these
       textures, less the margin; one cap is found under which every texture
       at the smaller of its wanted size and the cap fits: the near ones give
       way only where all of them cannot fit;
     - a texture that changes size is loaded again alone under a limit of its
       own (`TextureLimit::set_for`), and the materials that read it are
       marked changed once it is in. It goes down when room is short or when it
       is wanted at a quarter of its size; up when it is wanted larger and fits
       beside what is free, nearest-wanted first, at most 256 MiB in flight;
     - the scene counts as ready once its first view has settled (readiness
       condition `textures_streamed`).

     `BEVY_RENDER_TARGETS_TEXTURE_STREAMING=off` turns it off, and the whole
     scene is stepped instead: once it is up, what is free is measured each
     time things settle: under half the margin, its textures are loaded again
     one size down; where the next size up fits whole beside them (both are
     there while they are loaded again) with the margin to spare, one size up.
     A scene stepped down is not stepped up again.

  Streamed, held to 4 GB on an RTX 4090 (Vulkan): Beach House settled in
  19 s with 0.8 GB of textures (6 at 4096, 10 at 2048, 41 at 1024, 112 at
  256; 2243 MiB in use, images 1182); Atompunk Factory in 28 s with 1.2 GB
  (8 at 4096, 17 at 2048, 60 at 1024, 90 at 256; 3535 MiB in use of 4096,
  75 fps); Megastructure as authored in 3 s; a switch Megastructure,
  Atompunk Factory, Megastructure gave each the same sizes as a first load.
  Stepped as a whole instead (streaming off), held to 4 GB: Megastructure as
  authored (1155 MiB in use), Beach House at 1024 (2209), Atompunk Factory at
  1024 (3223). Not held: Beach House as authored. Where nothing is known of the device's memory,
  the limit is the one its size gives at start-up (16 GB and more as
  authored, 8 to 16 GB 2048, 4 to 8 GB 1024, under that 512).
  `BEVY_RENDER_TARGETS_TEXTURE_LIMIT=2048` (or `off`) sets it on any GPU and
  turns the rest off. The log says what was chosen and from what:
  `Scene textures for beach-house: at most 1024x1024, 0.7 GB for 176 textures
  in 1.7 GB of room, ...`.
- **The channels the material reads.** A normal map keeps two (Bevy rebuilds
  the third: `TWO_COMPONENT_NORMAL_MAP`), an occlusion map one. What a texture
  is comes from the glTF's materials, read as the glTF starts loading (a glTF
  extension handler), never from its name. A texture any other slot reads, or
  that two materials read differently, keeps four. A cut-out's base colour
  gets levels that keep its coverage.

Other images: a menu card is kept at 800 across; terrain layers, rocks and
plants are loaded for the CPU only, since the GPU gets the arrays and copies
made from them; a scene without a `[probe]` keeps a 1-pixel cubemap. There is
no cap on what goes to the GPU a frame: with a texture put off to a later
frame some materials draw wrongly (CHALLENGES.md, B55, open).

## Textures prepared when a pack is published

`brt-pack publish` prepares each pack before it seals it
(`bevy_render_packs::prepare`): every texture its glTF files name becomes a
Basis Universal file (UASTC, `textures/a.png` -> `textures/a.png.basis`)
with every mip level, and the glTF files point at it. As it loads, the engine
turns it into the GPU's own compressed format (BC7 where the GPU has BC, ASTC
on Apple's GPUs without it, ETC2 elsewhere): one byte a texel, against four for
the uncompressed texture the PNG becomes. The texture limit above still
applies: the levels over it are left out as the texture loads, never below a
whole compressed block.

How each texture is made follows its use in the glTF's materials: colour (base
colour, emissive) as sRGB with its levels averaged in linear light, data
(metallic-roughness, occlusion) as linear numbers, a normal map with the
encoder's normal-map tuning, a cut-out's base colour with levels that keep its
coverage (`brt_texels`, the same code the engine uses for a PNG). The
authored pack is not changed: the prepared copy is `out/.prepared/<id>`, and
a texture is encoded again only when its source or its use changed
(`out/.cache/<id>-prepare.json`). `brt-pack prepare <pack> <out>` does it for
one pack folder.

Beach House, the same build from the authored pack and from the prepared one
(Vulkan, a 24 GB GPU, so no texture limit; the bench's own figures): the
scene's images 7472 MiB authored, 2686 MiB prepared (262 images either way),
and its textures ready after 9.6 s instead of 22.5 s, as there is nothing
left to decode or average at load time. The pictures are the same. On disk
the prepared textures are larger than the PNGs (2116 MB against 1093 MB for
162 textures): UASTC is GPU blocks with no entropy coding, which the seal
compresses (zstd level 19, as for any file where it pays: 31-72% of the
size, depending on the texture). UASTC's rate-distortion mode (RDO) is not
used: measured on Beach House textures, it made them only a few points
smaller than level 19 alone, at about 10 dB less PSNR, and took minutes on
some normal maps.

## A scene's meshes

A glTF primitive often has a vertex of its own at every corner of every
triangle, most of them the same as a neighbour's. `bevy_render_targets::weld`
welds every mesh that arrives from a file, or is put in again in place, in the
main world before the render world takes it (so the GPU only gets the welded mesh), many in parallel:
each vertex equal in every byte of every attribute is kept once, and the
triangles point at it through indices as wide as the file's (32-bit ones stay
32-bit: what Solari traces). It is
exact; nothing drawn changes. The second texture coordinates (`UV_1`) are
dropped from a primitive whose material, as the glTF says, reads none of its
textures with them. Meshes with morph targets, and meshes made in code, are
left as they are.

Bevy's mesh allocator keeps meshes in shared buffers (slabs) that grow as
meshes go in, never shrink, and are let go only when empty; by default one
grows to 512 MiB. A mesh that outlives the scenes (the sky's, the clouds',
the menu's) then holds a slab the biggest scene grew: Megastructure after
Dragon Graveyard held 566 MiB of slabs for 9 MiB of its meshes, on Vulkan and
Metal. `bevy_render_targets` holds a slab to 32 MiB (`MESH_SLAB_LARGEST`):
a scene's meshes fill slabs of their own that go with the scene, a mesh
larger than that gets a buffer of its own, and drawing is batched per slab.



A terrain's ground (`bevy_terrain2`) is made in code from its heightmap, in
chunks, each at the level of detail its distance asks for. A chunk is built
only at the level drawn, the nearest chunks first and at most 64 a frame, and
the mesh it had goes when it changes level: every level of every chunk was
held before, 18,816 meshes for Atompunk Factory's 4,704 chunks. Atompunk
Factory held to 4 GB (RTX 4090, Vulkan): meshes 721 -> 203 MiB, mesh buffers
731 -> 219 MiB, vertices 11.2 M -> 3.8 M.

## Shadow maps

Bevy draws a spot light's shadow map as a layer of the directional lights'
shadow texture array, at the sun's size (16 MiB at 2048), and a point light's
as a cubemap: every lamp with shadows in view holds its share, lit or not.
`gpu_memory::shadows` keeps each pack lamp's author's wish (`ShadowWish`) and,
twice a second, gives shadow maps to the lamps that wish for them in order of
what they bring to the view (lit, in reach of the view, intensity over
distance squared), while they fit a sixteenth of the GPU's budget less the
sun's cascades; none under Solari, which traces them. A GPU with room keeps
every shadow its author gave. Atompunk Factory by day, held to 4 GB: its 26
night-only street lamps had taken 416 MiB of shadow layers; shadow maps 464 ->
48 MiB, in use 2911 -> 2469 MiB, 59 -> 141 fps, the picture the same.

## Terrain layers

A terrain's layers (colour, normal and data maps, tiled every few metres) are
three texture arrays. They are stacked at the next power of two over the
pixels one repeat covers from the viewer's height above the ground (no less
than 256, never over the authored size), and stacked again when that changes:
larger at once when the viewer comes down to the ground, smaller when they are
two sizes over what is needed. Atompunk Factory's 2048 layers are held at 1024
from eye height: images 1606 -> 1364 MiB.

## In the demo

- The Graphics menu starts with a line: `GPU memory: 3.1 of 3.7 GB used`,
  then one line per refused or not offered change with its reason (orange
  while there is one). It is not shown where the backend reports no budget.
- The rows list only what fits. The line under Anti-aliasing or Lighting says
  why a setting asked for at start-up (`BRT_UPSCALER`,
  `BRT_LIGHTING`, ...) does not run.
- `U` and `L` skip what is locked; `Y` skips a quality that does not fit.
- A capture plan sets a refused setting anyway and warns (`plan: quality
  Native AA: needs about ...; set anyway, the line records what runs`); a
  strict plan stops there. Every line carries `gpu_memory_mib` (`used`,
  `budget`, `available`, `source`) and, while something is refused,
  `gpu_memory_refused` (change to reason). An upscaler or lighting that does
  not fit is reported as unavailable with its reason, as any other.

## Limits

- The estimates are estimates. A feature that allocates more than its line
  says can still run the device out of memory. The margin is there for that,
  and the figures should be corrected from measurements (`gpu_memory_mib` in
  plan lines).
- The start-up check sees the memory as it is when the renderer is up,
  before the scene has loaded. A feature asked for at start-up that fits then
  but not beside the scene is not foreseen; once it runs it is never taken
  away. The Solari rule covers the case that matters most.
- With several cameras a lock is global: a target one camera runs is not
  locked for the others.
- The Metal query is not compiled on the Windows build machine; it is checked
  on a Mac.
- wgpu's own `MemoryBudgetThresholds` (wgpu 25 and later) makes allocations
  past a share of the budget fail with `OutOfMemory`. Bevy's default
  `RenderErrorHandler` turns that into a quit: a cleaner failure, not a refusal.
  It is not set here.

## Validating on a 4 GB RTX 3050 Ti

Build `cargo build -p demo --release --features full`, run Vulkan at
1920x1200 borderless as the menu fuzz did, with
`RUST_LOG=info,bevy_render_targets=debug`.

1. At start-up the log has `GPU memory: 3.9 GB of local memory` (about 4)
   and `GPU memory (VK_EXT_memory_budget): ...`.
2. Graphics menu: the first line reads `GPU memory: 2.x of 3.x GB used`.
   Solari is offered as on any GPU that traces rays; the budget gate prices
   it against what is free when it is chosen.
3. `BRT_MENU_FUZZ=30,1,Lighting|Denoiser|Restir,immediate` (group h, which
   quit before; `immediate` makes each press at once, as the menu did before
   staging, docs/demo.md "Applying settings"): no `OutOfMemory`, no invalid
   bind group, the run ends normally. Without `immediate` the presses are
   gathered and made together once they stop.
4. Step the Anti-aliasing row through every upscaler and the quality row
   through every quality (or `BRT_MENU_FUZZ=30,1,Upscaler|UpscalerQuality,immediate`,
   group a, 90 s). As memory fills, expect `INFO GPU memory: XeSS not
   offered: ...` and the like, the rows lose those entries, the menu line
   lists them in orange; no `XESS_RESULT_ERROR_UNKNOWN`, no `OutOfMemory`.
   When memory frees, `... fits again`.
5. `BRT_UPSCALER=xess` at start-up with the scene loaded and others
   tight: the line under Anti-aliasing says `XeSS: not available. needs about ...` or
   XeSS runs; never -1000.
6. A capture plan over the raster matrix (the memory slope plan): lines for
   refused cells carry `upscaler_unavailable` (or the plan's warning) with the
   memory reason and `gpu_memory_refused`; the run completes.
7. `BEVY_RENDER_TARGETS_MEMORY_GATE=off` reproduces the old behaviour, to
   compare.
