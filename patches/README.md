# Local patches to dependencies

The workspace `Cargo.toml` replaces these crates through `[patch.crates-io]`.
Each one is a copy of the published crate with the changes listed here, marked
`bevy-render-targets patch` in the source. To drop a patch, delete that crate's folder and its
`[patch.crates-io]` line. Six crates are patched: `wgpu-hal` and the five Bevy crates
(`bevy_render`, `bevy_render_macros`, `bevy_pbr`, `bevy_post_process`, `bevy_solari`). `bevy_render` and
`bevy_render_macros` share one change (bindless materials on DX12) and go together.

## `wgpu-hal` 30.0.2: core Vulkan features for XeSS

XeSS on Vulkan asks for `shaderStorageImageWriteWithoutFormat`, a Vulkan 1.0
feature. Bevy's `raw_vulkan_init` device callback can add extensions and
feature structs to the chain, but wgpu builds `pEnabledFeatures` from its own
private `PhysicalDeviceFeatures::core`, so a callback could not switch a core
feature on.

- Added `PhysicalDeviceFeatures::core_mut()` in `src/vulkan/adapter.rs`.
  `crates/bevy_upscalers/src/xess/vulkan.rs` ORs XeSS's core features into it.

Without XeSS this part has no effect.

## `wgpu-hal` 30.0.2: DX12 command allocators and lists

### What was wrong

FSR 3.1 frame generation lost the device on AMD's DX12 driver within 6-10 s
(`DXGI_ERROR_DEVICE_RESET`; DRED blamed another context and showed none of
ours in flight). The D3D12 debug layer reported "Kernel memory failure"
(message 834) at the loss, with ~20,000 live command lists at exit.

- wgpu-core opens a D3D12 command list for every pass, plus one for the
  barriers before it, and pools its command encoders (95 here).
- Upstream keeps each encoder's closed lists and its allocator for reuse. An
  allocator never shrinks: it keeps the memory of the biggest command buffer
  it recorded, and each closed list holds on to the allocator it last used.
- Frame generation records ~145 passes (~300 lists) into one encoder a frame.
  Over a few seconds every pooled encoder hosted it once, so every pooled
  allocator grew to its size. On AMD that memory is the driver's kernel
  memory; it ran out and Windows reset the GPU.

Intel's DX12 driver was not affected. Vulkan has the same problem with
Intel's driver; see the next section.

### What changed (`src/dx12/command.rs`, `mod.rs`, `device.rs`)

`CommandPools`, shared by a device's encoders:

- Closed lists go to one pool per device (at most 1,024 idle) instead of one
  per encoder; a list is not tied to an allocator (`Reset` takes one). Live
  lists fell from ~20,000 to the number in flight.
- A recording that goes past 64 lists (`MAX_LISTS_PER_ALLOCATOR`) continues
  on one of a few big allocators kept in the pool, and returns it on reset.
  The pooled encoders' own allocators stay small, and nothing is created per
  frame.

A first version replaced a big recording's allocator with a new one on every
reset. It fixed AMD but cost Intel's driver ~40% with frame generation on
(6.1/6.6 against 10.4/10.5 FPS), so allocators are now reused.

### Effect

FSR 3.1 Quality + frame generation x2, 1920x1200, DX12 (dev build, debug
layer off):

| GPU | Before | After |
| --- | --- | --- |
| RX 6850M XT, still camera | device lost after 6-10 s | 38.4 FPS rendered, 90 s clean |
| RX 6850M XT, tour | device lost | 43.7 FPS rendered |
| Iris Xe, still camera | 10.4/10.5 FPS, p99 254 ms | 11.0/11.2 FPS, p99 148 ms |

Kernel non-paged pool stays flat. Without frame generation nothing changes
(RX 6850M XT 70.8-74.8 FPS either way, run-to-run noise). The shared list pool
alone (allocators kept per encoder) still lost the device after 6 s.

## `wgpu-hal` 30.0.2: DX12 upload buffers on the Iris Xe

### What was wrong

wgpu turns suballocation off on DX12 for adapters named "Iris(R) Xe"
(`suballocation_supported`, wgpu issue 3552: wrong texture contents with
placed resources on that driver). Every buffer is then a committed resource,
and the driver takes close to 0.1 ms to create one and as long to release it.

wgpu-core makes a staging buffer for every `Queue::write_buffer` and
`write_texture` and destroys it when its submission has finished. Bevy writes
about 500 buffers a frame in the Bistro scene. A trace of the Iris Xe on DX12
(1920x1200, 4 s, about 50 frames):

| Span | Calls | Total | Per frame |
| --- | ---: | ---: | ---: |
| `StagingBuffer::new` | 25,015 | 2176 ms | 43.5 ms |
| `drop command buffer trackers` (releases them) | | 1311 ms | 26 ms |

### What changed (`src/dx12/suballocation.rs`)

- `UploadPool`: without suballocation, a buffer created with
  `MemoryFlags::TRANSIENT` that the CPU writes (wgpu-core's staging buffers,
  and nothing else) is taken from a pool and goes back to it when freed.
  Sizes are rounded up to a power of two from 64 KiB (what a committed buffer
  takes anyway) to 16 MiB; larger ones are not pooled.
- A class keeps at most 64 MiB idle, and a buffer nobody asked for in 5 s is
  released, 64 a class every half second, so a loading burst is given back.
- Reuse is safe as it is: wgpu-core writes all of a staging buffer before
  using it (and zeroes the ones it needs zeroed), and frees it only after the
  GPU has finished the submission. Buffers always decay to the common state.
- Adapters with suballocation (everything but the Iris Xe) do not take this
  path.

### Effect

Iris Xe, DX12, 1920x1200, no upscaler, Courtyard camera (dev build without
validation):

| | Before | After |
| --- | ---: | ---: |
| Recording | 34.2 ms | 6.5 ms |
| `queue.submit` | 21.7 ms | 5.5 ms |
| Present call | 6.4 ms | 0.5 ms |
| Frame times | 66 / 40 / 93 ms repeating | p50 65.5, p99 72.3 ms |
| FPS | 14.9 | 15.8 |

The frame rate moved little because the GPU was the limit once the CPU was
out of the way (51.8 ms of GPU work a frame). The demo's direct drawing on
Intel DX12 takes that to 21.1 FPS (`docs/demo.md`, "Direct drawing on Intel
DX12"). The RX 6850M XT does not take this path and is unchanged on DX12
(69.4 against 68.7 FPS).

## `wgpu-hal` 30.0.2: Vulkan command pools

### What was wrong

FSR 3.1 frame generation lost the device on Intel's Vulkan driver (Iris Xe)
5-10 s in, with "Out of memory". The cause is the same as on DX12: wgpu-core
records a command buffer per pass, and each pooled encoder kept every command
buffer it ever allocated, along with the memory behind it (its pool is reset
without `RELEASE_RESOURCES`). After the ~300-buffer frame-generation recording
had passed through every pooled encoder, the driver ran out. AMD's Vulkan
driver was not affected.

### What changed (`src/vulkan/command.rs`, `mod.rs`, `device.rs`, `adapter.rs`)

- A recording that goes past 64 command buffers (`MAX_KEPT_COMMAND_BUFFERS`)
  continues on a `BigCommandPool`. The device keeps these few pools and lends
  one to an encoder until its reset. The encoders' own pools stay small.
- On reset, the big pool takes back what it lent and returns to the device.
  The device destroys the pools when it is dropped.

A first version freed every command buffer past 64 on reset and released the
pool's memory. It fixed Intel but cost the RX 6850M XT a quarter of its frame
rate with frame generation on (43.0-44.7 against 59.7 FPS), so pools are now
reused.

### Effect

FSR 3.1 Quality + frame generation x2, 1920x1200, Vulkan, still camera (dev
build):

| GPU | Before | After |
| --- | --- | --- |
| Iris Xe | device lost after 5-10 s | 13.2 FPS rendered, 60 s clean |
| RX 6850M XT | 59.7 FPS rendered | 59.2 FPS rendered (v-sync bound) |

### Memory given back now and then (`src/vulkan/command.rs`, `mod.rs`, `device.rs`)

A reset without `RELEASE_RESOURCES` keeps the memory behind a pool's command
buffers for the next recording, so each pool held the memory of the biggest
recording it had had, for the rest of the run: an encoder's own pool that of
up to 64 command buffers, a big pool that of the longest recording. After a
heavy stretch (frame generation switched off, a burst of street-probe faces)
nothing came back.

- Each pool counts its resets (`resets`, on `CommandEncoder` and on
  `BigCommandPool`), and every 256th (`RELEASE_EVERY`) passes
  `RELEASE_RESOURCES`. The command buffers stay allocated, in the initial
  state, as after any reset.
- wgpu-core resets an encoder when its submission is done and hands out the
  last one released first, so the encoders in use are reset every frame or
  few: their memory comes back every few seconds, for one regrowth each
  time. An encoder no longer handed out keeps what its last recording took;
  the total stays bounded by the encoder pool's depth.

Not measured on a GPU yet. Watch the process's private bytes after frame
generation is switched off, and the frame time for a spike every few seconds
(none is expected: one pool in 256 resets regrows).

## `wgpu-hal` 30.0.2: Vulkan swapchain after a device loss

After a device loss, dropping a surface panicked in `release_resources`
("Trying to destroy a SwapchainAcquireSemaphore that is still in use by a
SurfaceTexture"). wgpu-core keeps a texture that was acquired before the loss:
neither presenting nor discarding it gets past its device check
(`present.rs`), and the surface is then dropped with it. wgpu releases such a
texture only while a thread is already panicking (wgpu issue 8243).

- `src/vulkan/swapchain/native.rs`: a semaphore that a surface texture still
  holds is left alone, with a warning, instead of the `expect`. It goes with
  the lost device.

Reproduced by destroying the device between acquiring and presenting on the
frame-generation thread (RX 6850M XT, Vulkan): the thread panicked before, and
the app now quits for the loss with nothing else in the log.

## `wgpu-hal` 30.0.2: DX12 shader names DXC can read

`src/dx12/shader_compilation.rs` (CHALLENGES.md, P24). DXC takes the shader
module's label as its main file's name, and on Windows a label with `:` (as
`bevy_hanabi`'s `hanabi:shader:utils`) names a file stream that is not there:
every pipeline of that module failed with "error reading". The characters a
Windows file name cannot have become `_` in the name given to DXC; the name
only labels messages and debug information.

## `bevy_render` and `bevy_render_macros` 0.20.1: bindless materials on DX12

### What was wrong

Bevy uses bindless materials only when the device can bind
`(textures + samplers) × slab size` samplers in one shader stage. The
`AsBindGroup` derive counts both textures and samplers.

- Upstream's slab size is 2048 everywhere except Apple platforms (64).
- D3D12's shader-visible sampler heap holds 2048
  (`D3D12_MAX_SHADER_VISIBLE_SAMPLER_HEAP_SIZE`).
- `StandardMaterial` counts 12 such bindings, and 18 with
  `pbr_transmission_textures`, which the Bistro demo enables. All of Bevy's
  texture features together bring it to 30.

So bindless was off on every DX12 device. Every material became its own bind
group and its own batch.

### What it cost

Bistro on DX12 made about 2,750 `Queue::write_buffer` calls and about 1,900
`Device::create_bind_group` calls per frame. Each write creates a staging
buffer, which takes about 7.5 µs on DX12. Vulkan, with bindless, made about
115 writes and 130 bind-group creations.

### What changed

- `bevy_render`: `auto_bindless_slab_resource_limit()`, which
  `BindlessSlabResourceLimit::Auto` resolves to. `RenderDevice::new` sets it
  to the largest power of two that leaves room for 32 bindings, capped at
  upstream's constant. That is 64 on DX12 and 2048 (unchanged) on Vulkan.
- `bevy_render_macros`: the derive calls that function instead of reading
  the constant `AUTO_BINDLESS_SLAB_RESOURCE_LIMIT`.

### Effect

1920x1200, AO and upscaler off, full scene:

| GPU | Backend | Before | After |
| --- | --- | ---: | ---: |
| RX 6850M XT | DX12 | 35 FPS | 70 FPS |
| RX 6850M XT | Vulkan | 75 FPS | 75 FPS |
| Iris Xe | DX12 | 4.7 FPS | 15.9 FPS |
| Iris Xe | Vulkan | 21 FPS | 21 FPS |

A fixed slab of 64 on every backend also worked, but cost Vulkan about 5%,
hence the per-device value.

Found with the Bistro demo's `trace` feature (see `docs/demo.md`, "Benchmark
mode"). Details in `docs/perf-baseline-2026-12-05.md` (removed). The process has one
value: an app that opens devices with different sampler limits gets the one
from the last `RenderDevice` created.

## `bevy_render` 0.20.1: screenshots of windows presented elsewhere

Frame generation (`bevy_upscalers`, `present/mod.rs`) takes a window's
surface away from Bevy and presents it from a thread of its own. Bevy keeps
rendering to the view the window's `ExtractedWindow` names. Screenshots,
however, looked the window up by its `SurfaceData`. With frame generation on,
both F12 and the bench's screenshot skipped the window ("Unknown window for
screenshot").

- `prepare_screenshots` (`src/view/window/screenshot.rs`) now uses the
  window's own size and `swap_chain_texture_view_format` when it has no
  `SurfaceData`. Windows with a surface are handled as before.

## `bevy_pbr` 0.20.1: reflection probes, glass and contact shadows

Four changes to Bevy's shaders. The last three are for views that an upscaler
draws below their full size; without an upscaler they compute the same numbers
as before.

### Reflection probes without parallax correction (`src/light_probe/environment_map.wesl`)

#### What was wrong

The reflection in the bistro's door glass was a blur of blocks 10 to 15 pixels
wide at 4K (leaves seen as squares), at any reflection resolution, and also at
the cubemap's sharpest level.

`compute_cubemap_sample_dir` turned the ray by the probe's inverse transform in
the case without parallax correction too, where the cubemap is at infinity and
the box only says where the probe applies. The transform includes the box's
size. The street probe in front of the door is 160 by 72 by 3.8 m: the ray's
component along the thin axis came out about 40 times too large, every pixel of
the pane looked up nearly the same few texels, and the reflection was
magnified about tenfold. The same direction went to the diffuse lookup. The
box's rotation also turned the cubemap away from the world axes the street
probe captures along.

#### What changed

- Without parallax correction the ray keeps its world direction.

#### Effect

With the glass made a mirror for the test, the door shows the building across
the street with its window bars sharp; the real glass shows a faint, sharp
reflection. A rotated probe without parallax correction no longer turns its
cubemap. This workspace has no such probe that needs it: the street cubemap is
captured along the world axes, and the dining room's probes are a solid colour.

### Glass under an upscaler (`src/transmission.wesl`)

#### What was wrong

With an upscaler (any of them), the shop windows showed a blocky picture of
the street, the street cubemap at its own resolution, where TAA showed the room
behind the glass. It changed as the camera turned. Frosted glass (the menu
boxes) was greyer and more grainy than under TAA.

Bevy's screen-space transmission reads the picture behind a transmissive
surface from a copy of the frame, at `offset_position`, a coordinate from 0 to
1 over the whole texture. To keep what is in front of the surface out of it, it
reads the depth prepass at `offset_position * view.viewport.zw`, which is the
right pixel only while the view fills its textures. An upscaled view is drawn
into a corner of them (`bevy_upscalers`, `main_pass.rs`, which makes
`View::viewport` that corner): the depth came from another part of the picture,
the background was thrown away wherever that depth was nearer than the glass,
and the shader showed the environment map in its place. For rough glass, the
blur's taps were spread over a share of the whole texture, wider than the
view by the output-to-render ratio, and could land outside the corner, on
pixels this frame never drew.

#### What changed

- `fetch_transmissive_background_non_rough` and
  `fetch_transmissive_background` read the depth at `offset_position` times the
  transmission texture's own size, the same coordinate the colour is read at.
- The refracted position and every blur tap are kept inside the view's own
  pixels (`clamp_to_view`), as they are kept on the texture's edge when the view
  fills it.
- The blur's spread is a share of the view, not of the texture (`view_share`).

#### Effect

Le Paris Club camera turned 40 degrees, 4K, RTX 4090, DLSS Quality: the window
shows the dining room as it does under TAA. On the menu box's frosted glass
the mean difference from TAA fell from 5.5 to 3.1 levels (DLSS at full
resolution: 2.2); the rest is the frosted texture rendered at two thirds of
the resolution.

### Contact shadows under an upscaler (`src/ssr/raymarch.wesl`)

#### What was wrong

Bevy marches contact shadows (and screen-space reflections) through the depth
buffer with coordinates from 0 to 1 over the whole texture. In an upscaled view
every step read the depth of another part of the picture: most real contact
shadows went missing and false ones appeared (a door's outline cast on the wall
beside it). Until this change `bevy_render_targets` switched contact shadows
off for upscaled views, which lost them under every upscaler.

#### What changed

- `depth_uv` maps the march's coordinate onto the view's corner and keeps it
  there; `depth_sample_linear` and `depth_sample_nearest` read through it.
- The step count is worked out in the view's pixels.

#### Effect

Le Paris Club, 4K, RTX 4090, against TAA at the same exposure, share of pixels
more than 20 levels off: DLSS Quality 2.47% before, 0.87% after (DLSS at full
resolution: 0.62%). The difference had been in every crevice: under the
scooter, inside the bushes, along the step.

### All three upscaled cases, measured

27 views (Le Paris Club, camera 2 and the dining room; sun at 35, 4 and -12
degrees; DLSS, FSR 3.1 and FSR 1 at Quality) against TAA, 4K, auto exposure:
0.08% to 0.82% of pixels more than 20 levels off, mean difference 0.8 to 2.5
levels. What is left is at edges, in foliage and on the smallest lights, where
the upscaler works from fewer pixels. XeSS (DX12, against TAA on DX12) at
Quality on Le Paris Club: 2.58% before the contact-shadow change, 0.83% after.

## `bevy_pbr` 0.20.1: VBAO without the open-surface veil

`src/ssao/ssao.wesl` (CHALLENGES.md, P14): the visibility bitmask has 32
sectors whatever the sample count, a band's ends are rounded to the nearest
sector instead of floor and ceil, and visibility divides by
`slice_count * 32`. A band thinner than half a sector no longer marks a
whole one, so flat open surfaces are no longer darkened by every occluder
in the radius.

A band whose rounded end is not past its start marks nothing (12 December
2026). Before, the start was held to sector 31 and the end to 32, so a band
of no width at the top of the range marked the last sector: a flat surface's
own samples on one side of every slice, a thirty-second of the light off
every open surface (0.973 of it left on an open wall in
`cargo test -p bevy_render_targets --test ao`; 0.992 now).

A broken SSAO shader does not fail loudly: the AO texture stays at zero and
the picture reads as "occludes everything". After a change here, look for
`failed to create shader module` in the log. A change to a `.wesl` file alone
may not make cargo rebuild `bevy_pbr`: check that the binary carries it.

## `bevy_pbr` 0.20.1: brushed metal without the texture feature

`src/render/pbr_fragment.wesl` (CHALLENGES.md, P22). The tangent and the
bitangent of a material's anisotropy were set only in a build with
`pbr_anisotropy_texture`; the lighting that divides by them runs in every
build. The block is under `VERTEX_TANGENTS && STANDARD_MATERIAL_ANISOTROPY`
now, with only the texture's lookup under `PBR_ANISOTROPY_TEXTURE_SUPPORTED`.
It also sat inside `!LOAD_PREPASS_NORMALS`, so a view with a normal prepass
had no direction either: a second block after it sets the direction from
the mesh's normal and tangent in that case.

## `bevy_pbr` 0.20.1: deferred materials in a view without a deferred prepass

`src/prepass/mod.rs` and `src/material.rs` (CHALLENGES.md, P23). With every
material deferred (Solari), a view that has a depth or normal prepass but no
`DeferredPrepass` (a reflection probe's capture camera) panicked:
`queue_prepass_material_meshes` unwrapped a deferred phase the view does not
have. A mesh now goes into the deferred phase only when its material is
deferred and the view has that phase, and into the view's forward prepass
phase otherwise. `queue_material_meshes` skips a deferred material only in a
view with `DeferredPrepass` (`Has<DeferredPrepass>`), so the other views draw
it forward.

## `bevy_pbr` 0.20.1: fog that is lit

`src/volumetric_fog/volumetric_fog.wesl` (CHALLENGES.md, P21). The light
that reaches a point in a fog volume was dimmed by the fog in one bounding
radius of the volume, whatever the point and the light. It is dimmed by the
fog between the point and where a ray towards the light leaves the volume's
box (`fog_towards`), for the sun and for lamps.

## `bevy_pbr` 0.20.1: morph targets on DX12

`src/render/mesh.wesl` and `src/prepass/prepass.wesl` (CHALLENGES.md, P18).
`morph_vertex` and `morph_prev_vertex` found a vertex's number within its
mesh from `vertex.index`, a copy of `@builtin(vertex_index)` made inside
`decompress_vertex`. naga's HLSL adds the draw's base vertex to that builtin
only where the entry point reads it; in a struct handed on to a function it
is `SV_VertexID`, without it. On DX12 a morphed mesh that does not begin its
vertex slab read another mesh's morph targets, or none, and stood still in
the picture, the prepass and the shadow map.

- Both functions take the index as an argument, and the entry points pass
  `vertex_no_morph.index`, next to the `instance_index` they already pass
  for the same reason (naga issue 2416).

`cargo test -p bevy_upscalers --test app a_morph` with `WGPU_BACKEND=dx12`
fails without it and passes with it.

## `bevy_pbr` 0.20.1: the sky's light from the camera that asks for it

`src/atmosphere/environment.rs` (CHALLENGES.md, W26). A camera with
`AtmosphereEnvironmentMapLight` gets a cubemap of the sky, drawn each frame
from the atmosphere's lookup textures, and is lit by it. Upstream,
`prepare_probe_textures` takes those lookup textures from "the first view
entity" with an atmosphere, once, and keeps them for as long as the probe
lives; and `atmosphere_environment` draws every probe again from every
atmosphere view, with that view's uniforms.

With one atmosphere camera that is the same thing. With two it depends on
which the query returns first. The demo has two: the player's camera and the
street probe's capture camera, which is switched off outside the Bistro. Its
lookup textures are never written. When the demo started in the Classroom or
in Sponza the player's sky light took them: a black cubemap, no sky light at
all, a room lit by one shaft of sun. After a scene change the new camera came
first in the query and the light was there.

- A probe that is on an atmosphere view takes that view's own lookup
  textures, and waits a frame for them if they are not made yet.
- Such a probe is drawn from its own view only.
- A probe that is not on a view borrows the first view's, as upstream.
- The lookup textures are borrowed again whenever the view's are no longer
  the ones the probe holds. Upstream's "once" is wrong for a window. A view's
  lookup textures come from the texture cache, which frees a texture nobody
  asked for in three frames. A window is not drawn for a few frames while it
  opens (and whenever it is minimised or hidden), so its camera comes back
  with new lookup textures, and the probe went on reading the old ones, which
  nothing writes: a black cubemap again. A camera that renders to an image
  never misses a frame, which is why offscreen mode did not show it.

The Classroom from a direct start, exposure fixed: mean picture level 39
before (of 255), 125 after, and 124 after a scene change, where it was 139
with the second camera's uniforms in it. The Bistro is unchanged (65.7): its
capture camera does draw. In a window, auto exposure on: 90 before the last
point, 117.8 after, which is offscreen's 117.8.

## `bevy_pbr` 0.20.1: entities whose mesh is not ready yet

The backport of bevyengine/bevy#25815 (merged into Bevy's main after 0.20.1).
`specialize_material_meshes` (`material.rs`), the prepass's
(`prepass/mod.rs`), `specialize_shadows` (`render/light.rs`) and
`specialize_wireframes` (`wireframe.rs`) skipped an entity whose `RenderMesh`
was not prepared yet without putting it back in the view's pending queue, as
they do when its material is not ready, so it was never drawn (CHALLENGES.md
P26, B55). Each now goes back in the pending queue.

## `bevy_pbr` and `bevy_post_process` 0.20.1: textures that outlived their component

Bevy keeps a view's render entity from frame to frame. A render system that
inserts a component holding a texture, and then skips the view, leaves the
component, and with it the texture, after the texture cache has let it go.
Three such cases held GPU memory after the demo had switched the feature off
(CHALLENGES.md, P15 to P17).

### Generated environment maps (`src/light_probe/generate.rs`)

The `SyncComponent` target of `GeneratedEnvironmentMapLight` was
`RenderEnvironmentMap` alone. `IntermediateTextures` (the intermediate
cubemap with its mips: 256 MiB at a face of 2048) and `GeneratorBindGroups`
(which hold the source cubemap and the filtered maps) stayed on the render
entity after the component was removed. The street probe removes it a few
frames after each cubemap, and on a resolution change the old set stayed
with them. Both are in the target now. The P12 `FilterCursor` is dropped as
before.

### Screen-space transmission (`src/transmission/texture.rs`, `mod.rs`)

`prepare_core_3d_transmission_textures` skips a view with 0 steps or no
transmissive mesh in view but left the `ViewTransmissionTexture` inserted
before: a copy of the main texture, 66 MiB at 4K in `Rgba16Float`. A skipped
view now loses it, and the texture is part of `ScreenSpaceTransmission`'s
sync target. Nothing reads it in those cases: the transmissive pass copies
into it only with steps and items, and the view bind group falls back to a
placeholder without it.

### Bloom (`bevy_post_process`, `src/bloom/settings.rs`)

`Bloom`'s sync target adds `BloomTexture` and `BloomBindGroups`: the mip chain
(a few MiB at 4K) stayed after bloom was switched off.

## `bevy_post_process` 0.20.1: depth of field under an upscaler

`src/dof/dof.wesl`, `src/dof/mod.rs` (CHALLENGES.md, P19). The pass runs on
the upscaled picture and read the depth at its own pixel, where a view with
a `MainPassResolutionOverride` keeps its depth in the top-left corner of the
texture. `DepthOfFieldUniform` has `depth_share` in the place of two of its
padding words: the main pass's size as a share of the view's picture, set
by `scale_depth_of_field_to_main_pass` (render world, `PrepareViews`), 1
without an override. `calculate_circle_of_confusion` reads the depth at
`origin + (fragment - origin) * depth_share`.

`cargo test -p bevy_upscalers --test app out_of_focus` is 31.5 dB without it
and 38.3 dB with it; the bar is 35.

## `bevy_post_process` 0.20.1: motion blur under an upscaler

`src/motion_blur/motion_blur.wesl`, `src/motion_blur/mod.rs` (CHALLENGES.md,
P20). As depth of field above: `MotionBlurUniform` has `prepass_share`, set
by `scale_motion_blur_to_main_pass`, and the shader reads the motion vectors
and the depth at the picture's point times that share. Upstream's WebGL2
padding is gone: the new field makes the struct sixteen bytes.

`cargo test -p bevy_upscalers --test app what_moves_is_blurred`: the edges of
a moving panel are 2 columns wide upscaled without it and 8 with it; 6 at
full resolution.

## `bevy_post_process` 0.20.1: auto exposure that stays off

### What was wrong

Taking `AutoExposure` off a camera did not stop auto exposure. The demo's
Auto exposure row (and `BRT_DETERMINISTIC`, which turns it off after the
first frames) left the exposure adapting: on the RTX 4090, after a camera
cut into the bar, the picture brightened from block luma 20 to 78 over about
ten seconds with auto exposure "off", and a capture plan's first capture
after a cut differed from a later one by FLIP 0.25.

- `extract_buffers` (`src/auto_exposure/buffers.rs`) collected the removals
  from `RemovedComponents<AutoExposure>`, which are main-world entities,
  and `prepare_buffers` removed them from a map kept by render entity:
  nothing was ever removed, and the node kept finding the view's buffer.
- `queue_view_auto_exposure_pipelines` (`src/auto_exposure/mod.rs`) only
  inserts `ViewAutoExposurePipeline`; the render entity of a view is kept,
  so the component stayed with it.

### The change

- `extract_buffers` looks up each removed camera's `RenderEntity`; a camera
  despawned with it has none, and its render entity is gone anyway.
- `queue_view_auto_exposure_pipelines` removes `ViewAutoExposurePipeline`
  from views that no longer have `AutoExposure`.
- A test in `buffers.rs` checks that a removal names the render entity
  (`cargo test -p bevy_post_process --lib auto_exposure`).

Turning auto exposure on again starts it from exposure 0, as a new camera
does.

### Reading what auto exposure reached (`AutoExposureReadings`)

Bevy keeps auto exposure's result in a GPU buffer only. Capture plans with
`exposure = "metered"` (docs/capture-plan.md) need it on the CPU, to freeze
it into the camera's `Exposure`.

`compute_average` (`auto_exposure.wesl`) works out a target exposure every
frame from that frame's histogram (the mean log2 luminance between the
`filter` percentiles, then the compensation curve), and moves the smoothed
state towards it at `speed_brighten`/`speed_darken`, exponentially within
`exponential_transition_distance` of it. The state is only where the
adaptation has got to; the target is what it settles at, and depends on the
picture alone. Metering reads the target:

- the shader writes `Metered` (binding 9, 16 bytes: `target_exposure`,
  `avg_log_lum`, `count`, `frame` = `globals.frame_count`) next to the
  state; `pipeline.rs` has the binding, `buffers.rs` the buffer
  (`METERED_SIZE`);
- each view's buffers get a 20-byte `MAP_READ` copy (`READBACK_SIZE`): the
  node copies the state to bytes 0-3 and `Metered` to 4-19 after its passes
  when the last copy has been read (`READBACK_*`), and `map_readbacks` maps
  it in `RenderSystems::Cleanup`, after the frame is submitted, as
  `gpu_readback` does;
- the values go to `AutoExposureReadings`, a resource shared by the main and
  render worlds, by main-world camera. `get` is the state in stops added to
  the view's exposure, as before; `reading` is an `AutoExposureReading` with
  the state (`stops`), the target (`target_stops`), `mean_log_luminance`,
  `count` and the `frame` it was computed on (a new frame is a new reading;
  frames whose copy would land on one still being read have none). It is a
  frame or two late.
  `insert(camera, stops)` stands in for the GPU in tests: a new frame with
  state and target both at `stops`.

Tests in `mod.rs` check the read-back's layout
(`cargo test -p bevy_post_process --lib auto_exposure`).

## `bevy_solari` 0.20.1: acceleration structures for what is traced, compacted once

### What was wrong

- `prepare_raytracing_blas` built a BLAS for every mesh that could be traced
  (`is_mesh_raytracing_compatible`) as it was sent to the GPU, whether or not
  any camera traced anything. A replaced or unused BLAS waits in
  `pending_deletions` for two TLAS builds; with no instance in the raytracing
  scene (Solari off from the start) no TLAS is ever built, so every scene's
  BLAS stayed. Reported by another project (PVCPC/delirium-physics#41, not
  merged there), not upstream. CHALLENGES.md S17.
- Each time a mesh was sent to the GPU its new BLAS was queued for
  compaction, and the old entry stayed in the queue. A mesh sent again before
  its first entry was served had two entries for one BLAS, which was then
  prepared for compaction twice: wgpu's validation error `Blas::
  prepare_compact_async: Compaction is already being prepared`, which quits
  the app. Met by another engine (Renzora's r1-alpha8 notes), not reported
  upstream. CHALLENGES.md S16.

### What changed (`src/scene/blas.rs`)

- `BlasManager::traceable` records, for every mesh as it is sent to the GPU,
  whether it can be traced, so a BLAS can be built later (Solari switched on
  after the scene loaded).
- Each frame `plan_blas` compares the meshes the raytracing scene's instances
  use (`RaytracingMesh3d` in the render world) with the BLAS there are: a
  mesh that an instance uses and that can be traced gets a BLAS if it has
  none; a BLAS whose mesh no instance uses, or which can no longer be traced,
  is retired. Instances already wait for a missing BLAS (`resolve_instance`
  deactivates them and retries; `changed_meshes` refreshes them), so the
  binder is unchanged.
- `drop_stale_compactions` takes the entries of meshes that have no BLAS at
  that point (retired, or sent again and about to get a new one) out of the
  compaction queue before the frame's new BLAS are queued: one entry per BLAS.
- A mesh whose GPU slices are not there yet waits for a later frame instead
  of unwrapping.

Tests in `blas.rs` (`cargo test -p bevy_solari --lib blas`): nothing is built
while nothing traces; a traced mesh gets one BLAS; a BLAS goes when nothing
traces its mesh or it cannot be traced; a mesh that cannot be traced gets
none; the queue keeps only meshes that still have their BLAS.

**Upstream:** both as a pull request to `bevy_solari`.

## `bevy_render` 0.20.1: mesh slabs that shrink again

### What was wrong

A general slab of the mesh allocator (`SlabAllocator`, `slab_allocator.rs`)
grows when what is put in it does not fit, and is only ever given back whole,
when nothing is left in it. A slab that kept one small mesh of the scene
before while a large scene came and went kept the large scene's size: after
Megastructure, Dragon Graveyard and Megastructure again, the mesh buffers
were 79-81 MiB against 7 the first time (steamos BC-250 and the Mac's A18 Pro,
memory-4, 16 December 2026). Not reported upstream. CHALLENGES.md P27.

### What changed (`src/slab_allocator.rs`)

- The allocator remembers each general slab that something was freed from
  and that still holds something (`slabs_with_frees`).
- `AllocationStage::commit` shrinks each of them that uses a quarter of its
  buffer or less (up to the end of its last allocation, `used_slots`) to
  twice what it uses, never under `min_slab_size`, unless it grows this
  frame. It goes through the same reallocation as growth: the used part is
  copied to the new buffer and the keys in it are reported displaced, so
  what caches the buffers (Solari's acceleration structures among them)
  rebuilds as it does after growth.

Test in `mesh/allocator.rs` (`a_slab_shrinks_when_what_made_it_grow_is_freed`):
a slab that grew for a hundred meshes is a quarter of that size or less once
they are freed, keeps the mesh that stayed and reports it moved, and does not
change on a frame that frees nothing; the steady-state tests still pass (a
mesh sent again every frame does not make a slab grow and shrink). The same
switch on an RTX 4090: 7 MiB of mesh buffers the second time, raster and
Solari, pictures unchanged.

**Upstream:** as a pull request to `bevy_render`.
