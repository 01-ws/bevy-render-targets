# Challenges

Every place where a dependency, a vendor SDK, a driver, an operating-system
interface or the Bistro asset did not do what this workspace needed, and what
the workspace does about it. The list exists so that each item can become an
upstream report, an upstream patch, or a documented local implementation.

Last checked 2026-12-08 against Bevy 0.20.1, wgpu 30 (`wgpu-hal` 30.0.2,
`naga` 30.0.2), DLSS SDK 310.9.16, AMD FSR SDK 2.4.0, `sp-fidelity` 0.3.3,
`fsr-sdk` 0.3.0, XeSS SDK 3.0.2 and `objc2-metal-fx` 0.3.2.

## How to read this

**Status** has four values:

| Status | Meaning |
| --- | --- |
| Patched | A local change to a dependency in `patches/` fixes it. |
| Worked around | This workspace's own code or configuration handles it. The dependency is unchanged. |
| Re-implemented | The workspace has its own implementation, because the existing one could not be used. |
| Open | Not solved. Recorded as a limit. |

**Upstream** names an issue or pull request where the repository records one.
"To report" marks the items `docs/remaining-work.md` lists for an upstream
report. The repository records no report filed from this workspace.

**Source** names the file that holds the evidence, and the function or section
in it. Measurements name their GPU. The test machines are an Intel Iris Xe,
an AMD RX 6850M XT, an NVIDIA RTX 3050 Ti, an NVIDIA RTX 4090 and an Apple
A18 Pro.

**How it was checked.** Every entry comes from the repository's code,
comments and documents. Section 1 was diffed against the published crates.
Entries B5, B6, B18, B42 and W1 were also read in the Bevy and wgpu sources.
The other entries state what the repository records.

**Parts.** Part 1 holds what applies to any Bevy app that uses these crates.
Part 2 holds what came up only because of the Bistro demo or its asset. An
entry keeps its ID wherever it sits, so the numbering has gaps.

**Whose code.** Bevy, wgpu and naga are upstream projects. Four third-party
crates from crates.io are named here: `sp-fidelity` (Steve Pryde), `fsr-sdk`
(Render-Slop-Manufactory), `objc2-metal-fx` (the objc2 project) and
`basis-universal` (Philip Degarmo). `bevy_cortao`, `bevy_render_targets`,
`bevy_upscalers`, the launcher and the demo are maintained in this workspace.
`bevy_upscalers` is derived from the third-party crate `bevy_framegen` 0.1.1
(Nils van Lück, MIT) and extended here; `THIRD_PARTY_LICENSES.md` says which
parts come from it. The handling named in entries that point at its upscaling
pipeline, DLSS binding, FSR 3.1 path and presenter comes from `bevy_framegen`.
Corrections to the workspace's own crates are documented in the code and are
not listed here.

## Part 1. General

### 1. Local patches to dependencies

The workspace replaces four crates through `[patch.crates-io]`. Each change is
marked `bevy-render-targets patch` in the source. Detail and tables are in
`patches/README.md`.

#### P1. Bindless materials are off on every DX12 device

- **Where:** `bevy_render` 0.20.1 (`render_resource/bindless.rs`,
  `renderer/render_device.rs`), `bevy_render_macros` 0.20.1
  (`as_bind_group.rs`).
- **Symptom:** every material is its own bind group and batch on DX12. The
  Bistro made about 2,750 `Queue::write_buffer` calls a frame on DX12 against
  about 115 on Vulkan.
- **Cause:** bindless needs `(textures + samplers) x slab size` samplers in one
  shader stage. The slab size is 2048. `StandardMaterial` counts 12 to 30 such
  bindings. D3D12's shader-visible sampler heap holds 2048.
- **Change:** `auto_bindless_slab_resource_limit()` fits the slab to the
  device's sampler limit: 64 on DX12, 2048 (unchanged) on Vulkan. The derive
  calls it instead of the constant.
- **Measured:** RX 6850M XT DX12 35 to 70 FPS. Iris Xe DX12 4.7 to 15.9 FPS.
  Vulkan unchanged.
- **Upstream:** to report (slab size against the D3D12 sampler heap).

#### P2. Screenshots skip a window that something else presents

- **Where:** `bevy_render` 0.20.1 (`view/window/screenshot.rs`,
  `prepare_screenshots`).
- **Symptom:** with frame generation on, F12 and the benchmark's screenshot
  log "Unknown window for screenshot".
- **Cause:** the window is looked up by its `SurfaceData`, which the
  frame-generation takeover removes.
- **Change:** without `SurfaceData` the window's own size and
  `swap_chain_texture_view_format` are used.
- **Upstream:** none recorded.

#### P3. Reflection probes without parallax correction bend the lookup by the box's size

- **Where:** `bevy_pbr` 0.20.1 (`light_probe/environment_map.wesl`,
  `compute_cubemap_sample_dir`).
- **Symptom:** the reflection in the bistro's door glass was magnified about
  tenfold: leaves showed as blocks 10 to 15 pixels wide at 4K.
- **Cause:** the ray is turned by the probe's inverse transform in the case
  without parallax correction too. The transform includes the box's size (160
  by 72 by 3.8 m here) and rotation.
- **Change:** without parallax correction the ray keeps its world direction.
- **Upstream:** none recorded.

#### P4. Screen-space transmission reads depth at the wrong pixel in a view drawn below its textures' size

- **Where:** `bevy_pbr` 0.20.1 (`transmission.wesl`,
  `fetch_transmissive_background_non_rough`, `fetch_transmissive_background`).
- **Symptom:** under any upscaler, shop windows showed the environment map
  instead of the room behind the glass.
- **Cause:** the depth prepass is read at `offset_position * view.viewport.zw`.
  That is the right pixel only while the view fills its textures.
- **Change:** the depth is read at `offset_position` times the transmission
  texture's size.
- **Upstream:** to report.

#### P5. Transmission blur taps spread over the whole texture and leave the view

- **Where:** `bevy_pbr` 0.20.1 (`transmission.wesl`).
- **Symptom:** frosted glass was greyer and more grainy under an upscaler than
  under TAA.
- **Cause:** the blur's spread is a share of the texture, not of the view. Taps
  could land on pixels this frame did not draw.
- **Change:** `view_share` scales the spread to the view. `clamp_to_view` keeps
  the refracted position and every tap on the view's pixels.
- **Measured:** frosted glass, mean difference from TAA 5.5 to 3.1 levels (RTX
  4090, 4K, DLSS Quality).
- **Upstream:** to report with P4.

#### P6. The contact-shadow march reads depth over the whole texture

- **Where:** `bevy_pbr` 0.20.1 (`ssr/raymarch.wesl`). Screen-space reflections
  share the march; this workspace has not tested them.
- **Symptom:** in an upscaled view most contact shadows went missing and false
  ones appeared.
- **Cause:** the march uses coordinates from 0 to 1 over the whole depth
  texture, and counts its steps in the texture's pixels.
- **Change:** `depth_uv` maps the coordinate onto the view's corner. The step
  count uses `view.viewport.zw`.
- **Measured:** pixels more than 20 levels off TAA, DLSS Quality: 2.47% to
  0.87% (RTX 4090, 4K). XeSS on DX12: 2.58% to 0.83%.
- **Upstream:** to report with P4.

#### P7. A device callback cannot enable a core Vulkan feature

- **Where:** `wgpu-hal` 30.0.2 (`vulkan/adapter.rs`), reached through Bevy's
  `raw_vulkan_init`.
- **Symptom:** XeSS on Vulkan needs `shaderStorageImageWriteWithoutFormat`,
  which wgpu never enables.
- **Cause:** wgpu builds `pEnabledFeatures` from its private
  `PhysicalDeviceFeatures::core`. A callback can add extensions and feature
  structs, not core features.
- **Change:** `PhysicalDeviceFeatures::core_mut()`.
- **Upstream:** none recorded.

#### P8. DX12 command allocators grow until AMD's driver loses the device

- **Where:** `wgpu-hal` 30.0.2 (`dx12/command.rs`, `dx12/mod.rs`,
  `dx12/device.rs`).
- **Symptom:** FSR 3.1 frame generation lost the device on the RX 6850M XT
  within 6 to 10 s (`DXGI_ERROR_DEVICE_RESET`). The debug layer reported
  "Kernel memory failure" with about 20,000 live command lists.
- **Cause:** each pooled encoder keeps its closed lists and its allocator. An
  allocator never shrinks. A recording of about 300 lists passes through every
  pooled encoder.
- **Change:** `CommandPools`: one closed-list pool per device (at most 1,024
  idle). A recording past 64 lists continues on a shared big allocator.
- **Measured:** RX 6850M XT: 38.4 FPS rendered, 90 s clean. A first version
  that recreated the allocator cost the Iris Xe about 40%.
- **Upstream:** none recorded.

#### P9. Vulkan command pools keep every command buffer

- **Where:** `wgpu-hal` 30.0.2 (`vulkan/command.rs`, `mod.rs`, `device.rs`,
  `adapter.rs`).
- **Symptom:** FSR 3.1 frame generation lost the device on the Iris Xe 5 to
  10 s in, with "Out of memory".
- **Cause:** as P8. A pool is reset without `RELEASE_RESOURCES`.
- **Change:** a recording past 64 command buffers continues on a
  `BigCommandPool` that the device lends out. One reset in 256 of each pool
  passes `RELEASE_RESOURCES` (`RELEASE_EVERY`), so a pool gives back the
  memory of a heavy stretch instead of keeping its biggest recording for the
  rest of the run.
- **Measured:** Iris Xe: 13.2 FPS rendered, 60 s clean. A first version that
  freed the buffers cost the RX 6850M XT a quarter of its frame rate. The
  periodic release is not measured yet.
- **Upstream:** none recorded.

#### P10. Every staging buffer is a committed resource on the Iris Xe

- **Where:** `wgpu-hal` 30.0.2 (`dx12/suballocation.rs`).
- **Symptom:** Iris Xe, DX12: 34.2 ms of recording and 21.7 ms of
  `queue.submit` a frame.
- **Cause:** wgpu turns suballocation off for adapters named "Iris(R) Xe"
  (wgpu issue 3552). wgpu-core creates a staging buffer for every
  `write_buffer` and `write_texture`. The driver takes about 0.1 ms to create
  one and as long to release it. Bevy writes about 500 a frame.
- **Change:** `UploadPool` reuses transient upload buffers where suballocation
  is off.
- **Measured:** recording 6.5 ms, submit 5.5 ms.
- **Upstream:** wgpu issue 3552 is the reason suballocation is off. No report
  for the pool.

#### P11. Dropping a surface after a device loss panics

- **Where:** `wgpu-hal` 30.0.2 (`vulkan/swapchain/native.rs`,
  `release_resources`).
- **Symptom:** "Trying to destroy a SwapchainAcquireSemaphore that is still in
  use by a SurfaceTexture".
- **Cause:** wgpu-core keeps a texture acquired before the loss. Neither
  presenting nor discarding it passes the device check.
- **Change:** a semaphore that a surface texture still holds is left alone,
  with a warning.
- **Upstream:** wgpu issue 8243.

#### P12. Generated environment maps are filtered in one frame

- **Where:** `bevy_pbr` 0.20.1 (`light_probe/generate.rs`,
  `environment_filter.wesl`).
- **Symptom:** a scene that re-captures its environment map while the light
  changes stutters at each capture. The Bistro street probe on the BC-250 at
  2560x1440 had 4-frame bursts of 33-54 ms against an 18 ms median, and
  under the tour's moving sky the 1% low was 24.5-27 FPS against 43 without
  the probe.
- **Cause:** `GeneratedEnvironmentMapLight` convolves the whole cubemap
  (radiance at every mip, and irradiance) in one frame, and does it again
  every frame the component stays.
- **Change:** the convolution is cut into items of at most 8 M sample-texels:
  a mip level for a run of faces, a single face where a mip does not fit, or
  the irradiance pass. One item is dispatched a frame, and the previous
  filtered map stays bound until the new one is complete. `filter_frames(size)`
  says how many frames a map takes (18 for 1024^2). The settled result
  matches the one-frame filter within run-to-run noise. On the same tour:
  1% low 31.2-32.6, mean 59.2-59.6 against 54-55 FPS, and the filter is gone
  from the frame-time tail.
- **Upstream:** a candidate for Bevy, as time-sliced filtering of generated
  environment maps.

#### P13. Taking `AutoExposure` off a camera does not stop auto exposure

- **Where:** `bevy_post_process` 0.20.1 (`auto_exposure/buffers.rs`,
  `auto_exposure/mod.rs`).
- **Symptom:** with auto exposure switched off (the menu row,
  `BISTRO_AUTO_EXPOSURE`, or a capture plan's determinism mode), the
  picture kept adapting for about ten seconds after a camera cut. After a cut
  into the Bar, the block luminance went from 20 to 78.
- **Cause:** `extract_buffers` collects removals as main-world entities, and
  `prepare_buffers` removes them from a map keyed by render-world entities,
  so nothing is removed. `queue_view_auto_exposure_pipelines` only ever
  inserts the per-view pipeline, so the pass keeps running.
- **Change:** removals are mapped to their render entities, and the stale
  pipeline component is taken off views without `AutoExposure`. Tested; the
  same cut is still within about a second.
- **Upstream:** a Bevy bug report and fix.

#### P14. VBAO lays a dark veil over open surfaces

- **Where:** `bevy_pbr` 0.20.1 (`ssao/ssao.wesl`, `updateSectors` and the
  visibility sum).
- **Symptom:** VBAO darkens flat, open surfaces that the ray-traced AO
  reference leaves almost alone. In the Bar (camera 5) the ceiling came out
  8% darker and the open floor 18%, against 1.6% and 10% in the reference.
  VBAO had the worst AO there of the four techniques (dE 1.23 against the
  reference; CORTAO 0.84).
- **Cause:** the visibility bitmask has as many sectors as samples per
  slice, and `updateSectors` floors a band's start and ceils its width. A
  band thinner than a sector still marks a whole one, so any occluder within
  the radius darkens the hemisphere a little. It is a bias, not noise, so
  TAA does not average it out.
- **Change:** the mask has 32 sectors whatever the sample count, both band
  ends are rounded to the nearest sector, and visibility divides by
  `slice_count * 32`. It is still a union, so overlapping occluders are
  counted once. Measured on the BC-250 (steamos-pi, investigate-vbao-2): Bar
  dE 1.228 to 1.024, FLIP 0.0747 to 0.0576, ceiling veil 8% to 3.7%;
  outdoors (camera 0) within the run-to-run floor. Creases stay lighter
  than the reference (the wall 0.877 against 0.727), as in every
  screen-space technique here. A fractional-width variant scored the same
  but counts overlapping bands twice; plain rounding left the weakest
  creases.
- **Upstream:** a candidate for Bevy, with the measurement.

#### P15. A generated environment map's filter state outlives it

- **Where:** `bevy_pbr` 0.20.1 (`light_probe/generate.rs`, the
  `SyncComponent` target of `GeneratedEnvironmentMapLight`).
- **Symptom:** GPU memory stayed up after the street probe's filter was done.
  At a face of 2048 the intermediate cubemap alone is 256 MiB, and the bind
  groups kept the source cubemap and the last filtered maps with it, also
  after a resolution change had replaced them.
- **Cause:** removing the component removes `RenderEnvironmentMap` from the
  render entity and nothing else. `IntermediateTextures` and
  `GeneratorBindGroups` stay, holding their textures after the texture cache
  has let them go.
- **Change:** both are part of the component's sync target and go with it.
- **Upstream:** a Bevy bug report and fix.

#### P16. The transmission texture stays when transmission is off

- **Where:** `bevy_pbr` 0.20.1 (`transmission/texture.rs`,
  `prepare_core_3d_transmission_textures`; `transmission/mod.rs`).
- **Symptom:** with `ScreenSpaceTransmission::steps` at 0 (the demo's Debug
  row), or no transmissive mesh in view, the view kept its copy of the main
  texture: 66 MiB at 4K.
- **Cause:** the system skips such a view without taking off the
  `ViewTransmissionTexture` it inserted before, and removing the component
  leaves it too.
- **Change:** a skipped view loses the texture, and it is part of the
  component's sync target.
- **Upstream:** a Bevy bug report and fix.

#### P17. Bloom's texture stays after `Bloom` is removed

- **Where:** `bevy_post_process` 0.20.1 (`bloom/settings.rs`, the
  `SyncComponent` target of `Bloom`).
- **Symptom:** the bloom mip chain (a few MiB) and its bind groups stayed on
  the view after bloom was switched off.
- **Cause:** the sync target lists `Bloom` and `BloomUniforms` only.
- **Change:** `BloomTexture` and `BloomBindGroups` are in the target.
- **Upstream:** a Bevy bug report and fix.

### 2. Bevy 0.20.1, handled without a patch

#### 2.1 Views drawn below their textures' size

An upscaled view draws into the top-left corner of full-size textures
(`MainPassResolutionOverride`).

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B1  | Bevy heeds the override where it sets a pass's viewport and hardly anywhere else. Shaders, light clusters, ambient occlusion and the transmissive pass use the full size: lights go out, AO and fog are off, transmissive surfaces draw outside the corner. | `shrink_views`, `shrink_cameras` and `shrink_uniforms` make the view the corner while the world is drawn, and `restore_views` undoes it. `viewport_offset()` finds the uniform field instead of counting bytes. Test: lights 45 dB, transmission 40 dB. | Worked around | `crates/bevy_upscalers/src/main_pass.rs` |
| B2  | Still wrong on an upscaled camera: `MotionBlur`, `DepthOfField`, a `FogVolume` seen from outside, gizmo and wireframe line width. Light clusters are a frame late when the render resolution changes. | None. | Open | `crates/bevy_upscalers/README.md` |
| B3  | The prepass depth is a depth-aspect texture at main-pass size. The upscalers want a float texture of exactly the render size. | `copy_inputs` copies colour, depth and motion vectors with one compute pass per view. | Worked around | `crates/bevy_upscalers/src/inputs.rs` |

#### 2.2 Device creation and backends

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B5  | With `raw_vulkan_init` (needed by DLSS and XeSS on Vulkan) Bevy creates a Vulkan instance first and renders with Vulkan wherever a Vulkan driver exists, whatever `WgpuSettings::backends` or `WGPU_BACKEND` says. | `render_creation` creates the DX12 instance, adapter and device itself and returns `RenderCreation::manual`. The app must set it on `RenderPlugin`. | Worked around | `crates/bevy_upscalers/src/render_creation.rs`; `bevy_render` `renderer/raw_vulkan_init.rs` |
| B6  | With `raw_vulkan_init`, release builds remove `InstanceFlags::VALIDATION_INDIRECT_CALL` even when DX12 is used. On DX12 wgpu needs the flag: without it indirect draws get their instances wrong. | `render_creation::dx12` sets the flag again. | Worked around | `crates/bevy_upscalers/src/render_creation.rs`; `bevy_render` `settings.rs` |
| B7  | `raw_vulkan_init` does not build on Apple platforms. | `dlss` is opt-in. `xess` enables it through a Windows-only `bevy_render` dependency. `cargo xtask dist` adds `--features full` only on Windows and Linux. | Worked around | `crates/bevy_upscalers/Cargo.toml`; `xtask/src/main.rs` |
| B8  | Device extensions and features can only be requested while Bevy creates the device. | `FrameGenPlugin` must be added before `DefaultPlugins` for DLSS and XeSS on Vulkan. | Open | `crates/bevy_upscalers/src/lib.rs` |
| B10 | `WGPU_ADAPTER_NAME` falls back to Bevy's own pick without an error when the name is not found. | `validate_bistro.ps1` fails and `bench_bistro.ps1` warns when the logged adapter differs. | Worked around | `docs/validation-matrix-2026-12-04.md`; `scripts/validate_bistro.ps1` |
| B11 | Cameras that are equal in target, format and MSAA share their main textures, so their usages must stay equal. | `prepare_upscalers` adds `STORAGE_BINDING` to every camera with the same key. | Worked around | `crates/bevy_upscalers/src/upscaling.rs` |
| B49 | OpenGL is not built: Bevy's wgpu has no `gles` feature here, so `WGPU_BACKEND=gl` finds no adapter and Bevy panics with "Unable to find a GPU". With `gles` on (tried on the BC-250, Mesa 26.3.1) the adapter is found, then the frame-generation inputs fail validation (`Rg16Float` storage textures are not writable there, `crates/bevy_upscalers/src/inputs.rs`), and with those skipped the GL surface offers no present mode (`patches/bevy_render/src/view/window/mod.rs`). | The demo refuses a `WGPU_BACKEND` this build lacks, with this ID, instead of panicking. GL support would need all three. | Open | validation run 2026-12-09, AMD BC-250 on Linux (Mesa 26.3.1) |

#### 2.3 Ambient occlusion

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B12 | Bevy ships one AO technique (`ScreenSpaceAmbientOcclusion`, VBAO) and its PBR shaders have no input for another. | The camera keeps the SSAO component. `prepare_ambient_bridge` and its CACAO and HBAO forms replace the SSAO texture before `prepare_mesh_view_bind_groups`. | Worked around | `crates/bevy_render_targets/src/ao.rs` |
| B13 | `prepare_ssao_pipelines` adds `SsaoPipelineId` again every frame, and `Commands` are flushed after `Core3d`. | `disable_builtin_ssao` is an exclusive system. | Worked around | `crates/bevy_render_targets/src/ao.rs` |
| B14 | Bevy still creates the SSAO textures and bind groups for the bridged view. | None. A bridge resource of its own is planned. | Open | `crates/bevy_render_targets/src/lib.rs` (ambient bridge) |
| B16 | The normal prepass holds shading normals. A normal that faces away from the viewer made CORTAO write a black pixel. A normal map can make a flat wall occlude itself in CACAO. | CORTAO mirrors such a normal (`toward_viewer`). The CACAO case is accepted. | Worked around (CORTAO), Open (CACAO) | `src/shaders/cortao_main.wgsl`; `docs/cacao.md` |
| B17 | VBAO has no WebGPU support. On the RX 6850M XT with DX12 it is the most expensive AO (1.54 ms against 1.05 ms on Vulkan). | Capability flag. CACAO is the cheaper choice there. | Open | `docs/support_matrix.md`; `docs/perf-baseline-2026-12-05.md` |

#### 2.4 Output and sky

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B34 | HDR display output is not in Bevy 0.20. | None. The upscalers' HDR paths wait for it. | Open | `docs/remaining-work.md` |
| B35 | `render_sky` is a private system. The SVGF filter cannot be ordered against it. | None. Both orders give a correct picture. | Open | `docs/svgf.md` |

#### 2.5 Frame generation and presentation

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B45 | Bevy presents each rendered frame once. Frame generation has to present more. | `present/` takes the window's surface over: it removes `RawHandleWrapper` and `SurfaceData`, creates its own surface and presents from a thread. It uses public API only and is the part most likely to break on a Bevy update. | Worked around | `crates/bevy_upscalers/src/present/mod.rs` |
| B46 | Bevy drops the surface of a closing window before other systems run. A minimised window has no size and Bevy makes it one pixel. On Apple platforms dropping the last window handle waits for the main thread and deadlocks at exit. | The takeover is skipped for a minimised window. The presenter is removed on `WindowClosing`. The handle is released at once on macOS and iOS. | Worked around | `crates/bevy_upscalers/src/present/mod.rs`; `lib.rs` |
| B47 | Parts of Bevy panic when the device is lost, `Readback` included. | Tests provoke another error and despawn readbacks first. | Open | `crates/bevy_upscalers/tests/app.rs` |

### 3. wgpu 30 and naga 30, handled without a patch

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| W1  | The DX12 backend has no `BUFFER_BINDING_ARRAY`. `bevy_solari` requires it, so Solari does not run on DX12. FSR 4 runs on DX12 only (A2), so it cannot be combined with Solari. (DX12 does offer `EXPERIMENTAL_RAY_QUERY`.) | The camera stays rasterised and `LightingReasons::solari` says why. | Open | `crates/bevy_render_targets/src/solari.rs` (`missing_reason`); `wgpu-hal` `dx12/adapter.rs` |
| W2  | On DX12 wgpu exposes `SUBGROUP` only with DXC. FXC cannot compile FSR 3.1's subgroup shaders. | The `dxc` feature links Bevy's static DXC, or the app ships `dxcompiler.dll`. | Worked around | `crates/bevy_upscalers/src/fsr/mod.rs`; `docs/shipping.md` |
| W3  | wgpu does not hand out its DX12 command lists and lets nothing else record into them. NGX, FSR 4 and XeSS must record into a list. | `CommandLists`: own lists, allocators and a fence on wgpu's device and queue. The upscale is a queue submission in the middle of the frame. Its GPU time is in no diagnostic span. | Worked around | `crates/bevy_upscalers/src/native.rs`; `dlss/dx12.rs` |
| W4  | naga's SPIR-V backend panics on a pointer to a struct member passed as a function argument. | `naga_workarounds` rewrites the two `RectificationBox` calls to use a local copy. | Worked around | `crates/bevy_upscalers/src/fsr/backend.rs`. Upstream: wgpu issue 6875 |
| W5  | naga's HLSL backend emits the `textureDimensions` helper twice for two storage textures with the same HLSL type and different formats. DXC rejects the shader. | On DX12 each such call is replaced by a constant. | Worked around | `crates/bevy_upscalers/src/fsr/backend.rs` (`naga_workarounds`) |
| W6  | `rg16float` has no storage binding in WebGPU core and no read-write storage. `R16Float` storage is not guaranteed either. | Every upscaler needs `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`. FSR's texture is declared `rgba16float`. CACAO and HBAO are not offered without `R16Float` storage. | Worked around, part Open | `crates/bevy_upscalers/src/lib.rs`; `crates/bevy_render_targets/src/lib.rs` |
| W7  | An error raised while recording is reported only at the encoder's `finish`, where it invalidates the caller's whole encoder. | `CreationScopes` puts error scopes around each job's objects. On WebGPU the scopes resolve later and see nothing. | Worked around, Open on WebGPU | `crates/bevy_upscalers/src/fsr/backend.rs` |
| W8  | `create_buffer_init` panics on a lost device. Devices cannot be compared across instances. Not every object reports the loss. | `buffer_init` replaces `create_buffer_init`. A restart is tracked with a flag. | Worked around | `crates/bevy_upscalers/src/fsr/backend.rs`; `lib.rs` (`restart`) |
| W9  | wgpu clears a texture before its first use and does not see an external writer (NGX, MetalFX). It would wipe the first generated frame. | The crate clears each output itself and remembers it. | Worked around | `crates/bevy_upscalers/src/dlss/frame_generation.rs`; `metalfx.rs` |
| W10 | What `as_hal` returns holds a lock. Taking it twice panics. | Texture, view and adapter are described one at a time. | Worked around | `crates/bevy_upscalers/src/dlss/vulkan.rs` |
| W11 | wgpu keeps extension name pointers for the device's life. Once a buffer-device-address extension is enabled it allocates memory that takes an address, so the feature struct must be chained. wgpu chains neither `scalarBlockLayout` nor `mutableDescriptorType`. | Names are copied and leaked. The callbacks chain the feature structs. | Worked around | `crates/bevy_upscalers/src/dlss/vulkan.rs` (`enable`); `xess/vulkan.rs` |
| W12 | wgpu does not know which textures an SDK uses. Its Metal command buffers do not retain what they use. | Texture clones are kept until `on_submitted_work_done` or the list's fence. | Worked around | `crates/bevy_upscalers/src/dlss/ngx.rs`; `metalfx.rs` |
| W13 | A device has one queue. A present copy submitted after the next frame's work waits for all of it: a 13.2 ms stall on the RX 6850M XT with DX12. | Copies are submitted as soon as a surface texture exists. 40.9 to 60.0 FPS rendered. | Worked around | `crates/bevy_upscalers/src/present/thread.rs` |
| W14 | wgpu refuses to configure a surface while any thread submits. DX12 refuses a second swapchain for a window while the first is referenced. Some window systems only ever report `Suboptimal`. | Presenters are synced before any configure. Bevy's surface is dropped first. `Suboptimal` counts as success. | Worked around | `crates/bevy_upscalers/src/present/thread.rs`; `present/mod.rs` |
| W15 | wgpu 30 cannot chain `VK_NV_low_latency2` or `VK_NV_present_metering` to swapchains and submissions. | None. No NVIDIA Reflex and no hardware flip metering. | Open | `crates/bevy_upscalers/README.md` |
| W16 | WGSL and wgpu limits that FSR 3.1's shaders meet: a subgroup size cannot be forced, a texture atomic's previous value cannot be returned, no equivalent of `globallycoherent`, unused mip views cannot alias a written mip, a binding's dimension must match its texture's. On Metal: no read-write `Rg16Sint` or `Rg32Float` storage, and texture atomics only on textures created for them. | Each is handled in the backend. | Worked around | `crates/bevy_upscalers/src/fsr/backend.rs` |
| W18 | sRGB formats have no storage binding. | Frames are `Rgba8Unorm` with an sRGB view. | Worked around | `crates/bevy_upscalers/src/present/mod.rs` |
| W19 | Apple GPUs have no timestamp queries inside passes. | None. No per-pass GPU timings on Metal. | Open | `docs/remaining-work.md` |
| W20 | The same GPU has different names on DX12 and Vulkan, and the driver version sits in a different `AdapterInfo` field. AMD's Vulkan driver reports its trademark sign as "T". | The launcher merges GPUs by PCI id and reads the version per API. The demo cleans the name. | Worked around | `crates/bevy_render_launcher/src/lib.rs`; `crates/bistro_demo/src/main.rs` |
| W21 | wgpu has no D3D11 backend. WebGL2 has no compute shaders. | None. | Open | `README.md` |
| W22 | wgpu has no safe API for a device's memory: `AdapterInfo` has no size, and nothing reports the driver's budget or the process's use. `MemoryBudgetThresholds` (wgpu 25 and later) only makes an allocation past a share of the budget fail with `OutOfMemory`, which Bevy's default `RenderErrorHandler` turns into a quit. Nothing lets an application refuse a feature before it allocates. On DX12 the budget is on the adapter: a D3D12 device is no `IDXGIDevice`. | `gpu_memory::query` reads `VK_EXT_memory_budget`, `IDXGIAdapter3::QueryVideoMemoryInfo` and Metal's working set through `as_hal`, twice a second; the memory gate refuses a heavy feature that would not fit (`docs/gpu-memory.md`). | Worked around | `crates/bevy_render_targets/src/gpu_memory/query.rs` |

### 4. `bevy_solari` 0.20.1

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| S1  | Solari has no denoiser of its own. | Selectable denoisers: SVGF (R4), DLSS Ray Reconstruction, the MetalFX denoiser. | Re-implemented | `crates/bevy_render_targets/src/denoiser.rs` |
| S2  | Point and spot lights light nothing. Emission is read as radiance times the camera's exposure. | The demo multiplies lamp emission by 2000 and shop signs by 150 while Solari runs. | Worked around | `crates/bistro_demo/src/main.rs` (`stage_lamps`). Upstream: Bevy PR 25913 |
| S3  | Rays have no alpha test. A masked leaf card blocks rays as its whole quad. | Masked and transmissive materials stay out of the raytraced scene. `masked_block_rays` makes them solid cards. Trees cast no raytraced shadow. | Worked around, part Open | `crates/bevy_render_targets/src/solari.rs` (`SolariSceneRules`) |
| S4  | Solari panics on an emissive mesh with more than 65,535 triangles. | `light_fits` keeps such meshes out. | Worked around | `crates/bevy_render_targets/src/solari.rs` |
| S5  | Solari reads one vertex layout: position, normal, UV, tangent, 32-bit indices. | `make_ready` adds UVs and tangents and widens indices. | Worked around | `crates/bevy_render_targets/src/solari.rs` |
| S6  | `SolariPlugins` makes every opaque material deferred for the whole app. The camera needs a storage-capable main texture and no MSAA. | `sync_lighting` switches both only while a camera uses Solari and restores them. | Worked around | `crates/bevy_render_targets/src/solari.rs` |
| S7  | Without ReSTIR the 8 direct-light samples rarely include the sun in a scene with hundreds of lamps. Sunlit ground got one very bright sample in twenty-odd frames. | 32 samples when ReSTIR is off. | Worked around | `crates/bevy_render_targets/src/solari.rs` (`primary_di_samples`) |
| S8  | ReSTIR costs more than it gives once a denoiser runs: 65 ms a frame on the RX 6850M XT, 20 ms on the RTX 3050 Ti. | Off by default with every denoiser. | Worked around | `docs/solari-denoising.md` |
| S9  | Solari does not output diffuse and specular light apart. Mirrors and polished metal keep noise longer under SVGF. | None. | Open | `docs/svgf.md` |
| S10 | The guide-buffer shader (`resolve_dlss_rr_textures.wesl`) compiles only under Bevy's own `dlss` feature. | Own guide pass (R5). It has no primary surface replacement: a mirror is described as the mirror. | Re-implemented, part Open | `crates/bevy_render_targets/src/solari_denoise.rs` |
| S11 | Solari's picture is exposed, and the G-buffer's emission is not. | The SVGF shader scales the emission by the camera's exposure. An exposure change lags by the history length. | Worked around | `docs/svgf.md` |
| S15 | `bevy_solari` builds a BLAS for every mesh with its layout, traced or not, and keeps it until the mesh changes; the TLAS buffers keep their largest size. The meshes `make_ready` converts keep the layout (S5). The first activation therefore adds GPU memory that switching Solari off does not return. | Documented in `solari.rs` and logged on the first activation (`solari: N meshes ... converted`). Conversion stays lazy: converting at load would charge every run on a ray-query GPU. | Open | `crates/bevy_render_targets/src/solari.rs`; `bevy_solari` `scene/blas.rs` |

### 5. Vendor SDKs and third-party crates

#### 5.1 NVIDIA DLSS (NGX, SDK 310.9.16)

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| N1  | Bevy's built-in DLSS (`dlss_wgpu`) is Vulkan only and needs `DLSS_SDK`, the Vulkan SDK and clang at build time. It would bring a second NGX binding into the process. | NGX is declared by hand for Vulkan and DX12 (R6). Bevy's `dlss` feature must stay off. | Re-implemented | `crates/bevy_upscalers/src/dlss/ffi.rs`; `docs/upscalers.md` |
| N2  | NGX is not thread safe and exists once per process. | A process-wide mutex. | Worked around | `crates/bevy_upscalers/src/dlss/ngx.rs` |
| N3  | NGX leaves pipelines and other state in the command buffer. | NGX records into a command buffer of its own. | Worked around | `crates/bevy_upscalers/src/dlss/vulkan.rs` (`record`) |
| N4  | Vulkan allows only one of the two buffer-device-address extensions. | `enable` refuses when both would be enabled. | Worked around | `crates/bevy_upscalers/src/dlss/vulkan.rs` |
| N5  | A missing Ray Reconstruction library is reported only as a missing feature. Some older libraries expect `RTXValue` before the optimal-settings call. `DLSSG.MultiFrameCountMax` may be absent. | The crate adds "runtime not found: nvngx_dlssd.dll", sets `RTXValue` to 0, and reports 1. | Worked around | `crates/bevy_upscalers/src/dlss/ngx.rs` |
| N7  | NVIDIA ships NGX libraries for `windows/x86_64/msvc` and `linux/x86_64/gnu` only. | DLSS is compiled out elsewhere. | Open | `crates/bevy_upscalers/build.rs` |
| N8  | Not run: multi frame generation above x2, Linux on NVIDIA hardware, Ray Reconstruction with frame generation, HDR frame generation. | None. | Open | `docs/dlss.md` |
| N9  | No public DLSS 5 SDK was found on 2026-12-06. | None. | Open | `docs/remaining-work.md` |

#### 5.2 AMD FSR

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| A1  | AMD's loader (FSR SDK 2.4.0) picks its FSR 3.1.6 provider under the FSR 4 name on GPUs that cannot run FSR 4. On the Iris Xe and the RTX 3050 Ti the FSR 4 benchmark cell ran 3.1.6. | `fsr4::available` creates a probe context, reads the provider's name and reports FSR 4 unavailable unless it starts with 4. | Worked around | `crates/bevy_upscalers/src/fsr4.rs` |
| A2  | `fsr-sdk` 0.3 has no Vulkan backend, so FSR 4 runs on DX12 only. Its ABI is documented against SDK 2.3.0 and the workspace stages 2.4.0. It implements no frame generation. | None. The pair is tested (provider 4.1.2). | Open | `docs/fsr4.md`; the crate's README |
| A3  | FSR 4 costs more than it saves on RDNA 2: 60.1 FPS against 70.1 native on the RX 6850M XT. | None. | Open | `docs/fsr4.md` |
| A4  | `sp-fidelity-wgpu` 0.3.3 does not compile FSR's shaders with naga 30 on Vulkan or DX12 (W4, W5). Its conformance record is from Metal on one GPU. | `fsr/backend.rs` is a modified copy. `sp-fidelity` is pinned to `=0.3.3`, because the workarounds are exact string matches. A test checks that they still fit. | Worked around | `crates/bevy_upscalers/src/fsr/backend.rs`; `Cargo.toml` |
| A5  | `sp-fidelity` contexts are `!Send` (`Rc<RefCell<..>>`). | `Isolated<T>` with a private backend per effect behind a `Mutex`. | Worked around | `crates/bevy_upscalers/src/fsr/mod.rs` |
| A6  | The port compiles the interpolation pipelines on the first prepare, inside a recorded frame. | `compile_late_pipelines` runs a throwaway context first, on a thread. | Worked around | `crates/bevy_upscalers/src/fsr/frame_generation.rs` |
| A7  | The SDK's dispatch ignores the result of `fpExecuteGpuJobs`. | The backend records the first failing job and `check_jobs` reads it. | Worked around | `crates/bevy_upscalers/src/fsr/backend.rs` |
| A8  | The shader set is FidelityFX SDK 1.1.4 (FSR 3.1.4), not 3.1.6. Nothing was compared. | None. | Open | `docs/fsr31.md` |
| A9  | FSR 3.1 costs more than it saves on weak GPUs: 13.5 FPS against 21.2 native on the A18 Pro, break-even on the Iris Xe. | `Technique::Auto` prefers MetalFX on Apple. | Open | `docs/fsr31.md` |
| A10 | FSR 1 is spatial and wants an anti-aliased input. The frame the renderer hands it is aliased and jittered. | EASU and RCAS follow `ffx_fsr1.h` in WGSL, with exact reciprocals in place of its bit-trick approximations. The TAA pass in front is this crate's (R7). | Re-implemented | `crates/bevy_upscalers/src/fsr1.wgsl`; `docs/fsr1.md` |
| A11 | AMD attaches no binary to the FSR SDK release, and GitHub source archives have no fixed hash. | The script downloads the tag's archive and hash-checks the two DLLs. | Worked around | `scripts/fetch_vendor_sdks.ps1` |
| A12 | `sp-fidelity` calls its frame generation experimental and unsupported: visual artifacts remain, and no further work on it is planned. FSR 3.1 frame generation here runs on that feature (`frame-generation`). | None. | Open | the crate's README; `crates/bevy_upscalers/Cargo.toml` |
| A13 | The pin (A4) holds the workspace at `sp-fidelity` 0.3.3. Checked 2026-12-08: 0.3.4 adds devices without texture atomics and an SPD hand-off fix, and 0.3.5 corrects the chroma-to-luma coupling of FSR 3's RectifyHistory in linear HDR. | None. A move needs the backend copy and the string-matched workarounds checked again. | Open | `crates/bevy_upscalers/Cargo.toml`; the crate's commit log |
| A14 | Only DLSS provisions its runtime when it is built (`auto-install`). The FSR 4 runtime (`amd_fidelityfx_upscaler_dx12.dll` and its loader) is not: a fresh clone builds and runs without it, and every FSR 4 cell then reports `FSR 4 runtime not found` as *unavailable*, which is not a failure. A whole benchmark matrix passes without FSR 4 ever running: on 2026-12-09 the fleet's Windows checkout had not run it on any GPU. | Provisioned at build time, as DLSS is: `bevy_render_targets`' `fsr4` feature (on in the demo's default build) turns on `bevy_upscalers/auto-install`, whose build script, on Windows x64, downloads the pinned FSR SDK 2.4.0 tag archive, takes out only the two DLLs, checks their SHA-256 and caches them in `<target>/vendor-runtimes/FidelityFX-SDK-2.4.0/`. `find_dll` looks there last (after `BEVY_RENDER_TARGETS_FSR4_DLL`, the executable's folder, the current folder and `target/runtime`), from the executable's position, and loads the files only when they hash to the pins. A runtime that is still not found is `FrameGenError::RuntimeMissing`, carried as `UpscalerStatus::fsr4_runtime_missing` / `UpscalerReasons::runtime_missing`, and the benchmark reports it as `upscaler_failed` with `upscaler_missing_runtime: true`, not as `upscaler_unavailable`. `cargo xtask dist` takes the DLLs from the cache too. Not yet run on a fleet GPU. | Worked around | fleet sweep-1, 2026-12-09; `crates/bevy_upscalers/build.rs`, `crates/bevy_upscalers/src/runtime_dll.rs`, `docs/fsr4.md` |

#### 5.3 Intel XeSS (SDK 3.0.2)

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| X1  | XeSS on Vulkan needs a core feature wgpu never enables, and two feature structs wgpu does not chain. | P7 and W11. | Patched | `crates/bevy_upscalers/src/xess/vulkan.rs` |
| X2  | XeSS 3.0.2 refuses an Intel driver it does not support (`XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`, seen with 31.0.101.3962). | The result code becomes a hint. Driver 32.0.101.7095 is accepted. | Worked around | `docs/xess.md` |
| X3  | `xessGetVersion` reports 2.0.2 for the 3.0.2 SDK's runtime. | Logs and benchmark lines carry the runtime's value. | Open | `docs/xess.md` |
| X4  | XeSS leaves pipelines and descriptor sets bound. | Own DX12 list and own Vulkan command buffer. | Worked around | `crates/bevy_upscalers/src/xess/vulkan.rs` (`record`) |
| X6  | Intel ships no XeSS runtime outside Windows. | None. | Open | `crates/bevy_upscalers/src/lib.rs` |
| X7  | As A14, for `libxess.dll`: a clone without the staged runtime reports every XeSS cell, on DX12 and Vulkan, as *unavailable* (`XeSS runtime not found`). XeSS on Vulkan (added 2026-12-05) had therefore never run on the fleet. | As A14: the `xess` feature provisions the pinned XeSS SDK 3.0.2 archive (its SHA-256 and `bin/libxess.dll`'s checked) into `<target>/vendor-runtimes/XeSS_SDK_3.0.2/`, `find_dll` looks there last and loads it only when it hashes to the pin, and a runtime still not found is reported as a failure (`UpscalerStatus::xess_runtime_missing`, `upscaler_failed` + `upscaler_missing_runtime`), not as unavailable. Not yet run on a fleet GPU. | Worked around | fleet sweep-1, 2026-12-09; `crates/bevy_upscalers/build.rs`, `docs/xess.md` |

#### 5.4 Apple MetalFX and `objc2-metal-fx`

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| M1  | The scalers are Objective-C objects that encode themselves into an `MTLCommandBuffer`. wgpu cannot dispatch them. | Each frame is recorded into a wgpu encoder of its own through `as_hal_mut`. | Worked around | `crates/bevy_upscalers/src/metalfx.rs` (`encode`) |
| M2  | `objc2-metal-fx` does not bind `setWorldToViewMatrix:` and `setViewToClipMatrix:`. | A hand-written `msg_send!` with a `SimdFloat4x4`, after `respondsToSelector:`. | Worked around | `crates/bevy_upscalers/src/metalfx.rs` |
| M3  | By default the pipelines compile in the background and the first frames are empty. | `setRequiresSynchronousInitialization(true)`. | Worked around | `crates/bevy_upscalers/src/metalfx.rs` |
| M4  | Without auto exposure MetalFX clips scene-linear input at 2047. | `setAutoExposureEnabled(true)`. | Worked around | `crates/bevy_upscalers/src/metalfx.rs` |
| M5  | The denoised scaler has no content-size inputs. Its encode waits for the previous frame's command buffer to be submitted: a test that recorded several frames first hung. It needs macOS 26. | Colour and guides are exactly the render size. Tests submit each frame. | Worked around | `docs/metalfx.md` |
| M6  | The denoised scaler's conventions are not documented. | Taken from Bevy's open pull request and checked on the A18 Pro. | Worked around | `docs/solari-denoising.md`. Upstream: bevyengine/bevy#26306 |
| M7  | Where a very bright light meets dark metal, MetalFX's edge blending turns an orange glow slightly yellow. | None. A fix would cost two more full-screen passes. | Open | `docs/metalfx.md` |
| M8  | The supported scale range is per device. | A preset outside it is refused with both bounds. | Open | `docs/metalfx.md` |

#### 5.5 Other crates and libraries

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| C2  | In tests, gilrs with `windows-core`'s WinRT factory cache crashes the second app (`STATUS_ACCESS_VIOLATION` in `RawGameControllers`). | `keep_com_alive` calls `CoIncrementMTAUsage` once. | Worked around | `crates/bevy_upscalers/tests/common/scene.rs` |
| C3  | No AO or cloud crate on crates.io fits: `bevy-volumetric-clouds` 0.2.0 targets Bevy 0.18 and replaces the sky, `bevy_weather` 0.2.0 and `bevy_atmos` target 0.19, `bevy_elements` 0.8.1 is a whole environment system, `gtao-pass-wgpu` 0.1.1 is a raw wgpu pass. | CACAO, HBAO and the clouds are written here (R2, R3, R8). | Re-implemented | `docs/targets.md` |
| C4  | NVIDIA HBAO+ 4.0 is a binary for DX11 and DX12 only. | HBAO is written from the 2008 paper (R3). | Re-implemented | `docs/targets.md`; `docs/hbao.md` |
| C5  | Other denoisers do not fit: AMD FSR Ray Regeneration needs an RX 9000 GPU and DX12, NVIDIA NRD's licence forbids an open-source port, Intel OIDN is not real-time. | SVGF is written here (R4). | Re-implemented | `docs/solari-denoising.md` |
| C6  | Recorded in the presenter's code and not seen in this project: with Hyprland 0.56 and Mesa 26.2 the compositor stops giving images back for seconds after a present-mode switch with frames queued. | A 60 ms drain before the switch. | Worked around | `crates/bevy_upscalers/src/present/thread.rs` |

### 6. Drivers and operating systems

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| D2  | AMD's DX12 driver runs out of kernel memory with wgpu's command allocators. Intel's Vulkan driver runs out of memory with wgpu's command pools. | P8 and P9. | Patched | `patches/README.md` |
| D3  | Intel's DX12 driver takes about 0.1 ms per indirect draw with a first instance, and about 0.1 ms to create or release a committed buffer. | B36 and P10. | Worked around, Patched | `docs/perf-baseline-2026-12-05.md` |
| D4  | The Iris Xe has no ray queries. | No Solari there. | Open | `docs/bistro.md` |
| D7  | With Windows Graphics Tools installed, a dev build on DX12 loads the D3D12 debug layer: 30 instead of 72 FPS on the RX 6850M XT. | `WGPU_VALIDATION=0` for timing. | Worked around | `CONTRIBUTING.md` |
| D8  | Some Vulkan drivers do not survive instances created at the same time. | Test apps are built one at a time. | Worked around | `crates/bevy_upscalers/tests/common/scene.rs` |
| D9  | Git for Windows puts GNU `tar` first on `PATH`. It reads neither zips nor `C:\` paths. `powershell -File` passes a comma list as one string. | Scripts call `System32\tar.exe` by path and split lists themselves. | Worked around | `scripts/fetch_vendor_sdks.ps1` |
| D10 | Windows editors and PowerShell 5 write a byte-order mark into `launcher.toml`. | `LauncherConfig::load` trims it. | Worked around | `crates/bevy_render_launcher/src/lib.rs` |
| D11 | A launcher that spawns the game and quits loses the Dock entry on macOS. Nothing may be written into a signed application bundle. | The launcher uses `exec`. Screenshots go to `~/Pictures/Bistro`. | Worked around | `crates/bevy_render_launcher/src/lib.rs`; `crates/bistro_demo/src/bench.rs` |
| D12 | macOS coalesces the timers of a thread that has not opted out: a sleep of 8 ms came back 20 to 60 ms late on the A18 Pro, whatever the thread's QoS class and in the foreground too. The present thread's sleep missed its deadline and a frame went out late (`present::pacing::tests::sleeping_hits_the_deadline` failed every run). Latency QoS tier 0 measured as late as setting no policy. | The present thread sets `THREAD_LATENCY_QOS_POLICY` to tier 5 once (an 8 ms sleep then overruns by about 2 ms) and spins the last 3 ms of each wait on macOS. | Worked around | `crates/bevy_upscalers/src/present/pacing.rs` |
| D13 | Fedora Atomic desktops (Bazzite 45) ship no development headers. Building needs `alsa-lib-devel`, `systemd-devel` (libudev) and `wayland-devel` layered with `rpm-ostree`. `wayland-sys` caches its build-script result, so a missing `wayland-client.pc` stays hidden until that cache is rebuilt. | `rpm-ostree install --apply-live alsa-lib-devel systemd-devel wayland-devel`. | Worked around | validation run 2026-12-09, Bazzite 45 |

### 7. Written here because nothing existing fit

| ID  | What | Why the existing one was not used | Where |
| --- | --- | --- | --- |
| R1  | CORTAO in WGSL | The reference is HLSL. The port needs no `Gather` on integer textures, Shader Model 6.7 or 16-bit arithmetic, and writes the mip chain in separate dispatches to keep storage-texture bindings low. | `src/cortao.rs`; `src/shaders/` |
| R2  | CACAO in WGSL | FidelityFX CACAO is not in Bevy. This is a port of the technique, not of AMD's shader. | `crates/bevy_render_targets/src/cacao.rs` |
| R3  | HBAO in WGSL | C4. | `crates/bevy_render_targets/src/hbao.rs` |
| R4  | SVGF denoiser | S1 and C5. | `crates/bevy_render_targets/src/solari_svgf.rs` |
| R5  | Guide pass for Ray Reconstruction and the MetalFX denoiser | S10. | `crates/bevy_render_targets/src/solari_denoise.rs` |
| R6  | NGX binding for Vulkan and DX12 | N1. | `crates/bevy_upscalers/src/dlss/` |
| R7  | FSR 1 with a TAA pass | A10. | `crates/bevy_upscalers/src/fsr1.rs` |
| R10 | Ambient-only AO bridge | B12. | `crates/bevy_render_targets/src/ao.rs` |
| R11 | Frame-generation presenter | B45. | `crates/bevy_upscalers/src/present/` |
| R13 | GPU and API launcher | W20, and DX12 measured slower and has no Solari, so Vulkan is the default. | `crates/bevy_render_launcher/` |

### 8. Build, packaging and platforms

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| K2  | DLSS is the only feature that links a vendor library at build time. | `build.rs` downloads the pinned files and checks each SHA-256. | Worked around | `crates/bevy_upscalers/build.rs` |
| K4  | The vendor SDKs' licences forbid passing the SDKs on. | `vendor/` is ignored by git. A script fetches the DLLs, and a missing one only switches that upscaler off. | Worked around | `vendor/README.md`; `scripts/fetch_vendor_sdks.ps1` |
| K6  | A release with the DLSS runtimes needs NVIDIA's developer licence and the app's own project id. | None. | Open | `docs/remaining-work.md` |
| K9  | The licence texts of about 620 crates are not collected into the package. | None. | Open | `docs/remaining-work.md` |
| K10 | Patents: SVGF (US 10,600,167 B2) and HBAO (US 8,878,849 B2). | None. An open decision before a release. | Open | `docs/remaining-work.md` |
| K11 | macOS has Metal only: Vulkan there needs MoltenVK. MetalFX needs macOS 13, its denoiser macOS 26. | The launcher drops Vulkan on Apple. | Open | `crates/bevy_render_launcher/src/lib.rs` |
| K12 | Linux is untested. The vendor-DLL step is Windows only. | None. | Open | `docs/remaining-work.md` |
| K13 | WebGPU is implemented and not tested. | None. | Open | `README.md` |

### 9. Observed, cause not established

These need more work before a report.

| ID  | Observation | What is known | Source |
| --- | --- | --- | --- |
| O1  | Solari on the A18 Pro (Metal) lights with the sun only: no lamp light, no bounced or sky light in shade. The same build is correct on Vulkan. | The sun's light, its shadows and sky reflections are right. What fails needs a hit's mesh and material data. Auto exposure, clouds, the atmosphere, glass, the probes, the upscaler and the material maps were each ruled out. The fault is in `bevy_solari` or wgpu's Metal backend. | `docs/solari-denoising.md`; `docs/bistro.md` |
| O3  | wgpu's DX12 backend records a frame in about three times the CPU time of Vulkan: 8.0 against 2.6 ms on the RTX 3050 Ti. | Not investigated. | `docs/remaining-work.md` |
| O6  | Solari without ReSTIR and without a denoiser is too dark. | TAA rejecting the few very bright samples is a guess. | `docs/solari-denoising.md` |
| O7  | One Solari run on the Mac never finished loading. | Seen once. Not investigated. | `docs/remaining-work.md` |

## Part 2. Bistro only

These came up because of the Bistro demo or its asset. Several name an engine
fact, but each mattered only for this scene.

### 10. Bevy behaviour met in the demo

#### 10.1 Shading, glass, probes and sky

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B15 | Contact shadows darken the same crevices, contacts and leaves as ambient occlusion. With both on, 1.6% of the scene's pixels were more than 20 levels darker (RTX 4090, 4K, CORTAO). | Contact shadows are off by default and have their own menu row. | Worked around | `docs/bistro.md` ("Shadows and detail") |
| B18 | `ImageSamplerDescriptor::default()` is nearest on every filter. `ImagePlugin::default()` uses `ImageSamplerDescriptor::linear()`. An app that builds its own `ImagePlugin` from the descriptor's default reads every image without a sampler texel by texel, the filtered reflection maps included. | The demo's default sampler is `linear()`. | Worked around | `crates/bistro_demo/src/main.rs` (`main`) |
| B19 | Bevy uses a glTF file's sampler filters only while the default sampler is not anisotropic. | Anisotropy is opt-in (`BISTRO_ANISOTROPY`). | Worked around | `crates/bistro_demo/src/main.rs` (`main`) |
| B21 | Blended surfaces behind glass are not drawn: glass has written its depth by then. Every glass on the tables was empty. | Wine, beer and ice are made opaque. Water in a glass is still missing. | Worked around, part Open | `docs/bistro.md` ("Glass and the room behind it"). Upstream: Bevy issue 8742 |
| B22 | With 0 `ScreenSpaceTransmission` steps no copy of the picture exists and every pane is black. Bevy multiplies what is seen through glass by its base colour. Bevy fades reflections out below a reflectance of 0.5. | 1 step, a glass base colour of 0.92, reflectance 0.5 with the street cubemap. | Worked around | `crates/bistro_demo/src/main.rs` (`setup`, `fix_scene_materials`) |
| B23 | Refraction needs a thickness the scene's meshes do not have. | None. | Open | `docs/bistro.md` |
| B24 | Screen-space reflections need deferred rendering and do not apply to transmissive surfaces. The sky's environment map has no houses in it, so glass reflected the horizon. | The demo captures a cubemap of the street (R9). | Re-implemented | `docs/bistro.md` ("What the street reflects") |
| B25 | `GeneratedEnvironmentMapLight` sizes its filtered maps from the first cubemap it is given, needs a power-of-two face, and costs time every frame while it is on the entity. | `follow_resolution` removes it and retakes the cubemap on a size change. `light_probes` keeps it for 4 frames after each cubemap. | Worked around | `crates/bistro_demo/src/street_probe.rs` |
| B26 | A sun or moon disc in the captured cubemap is too bright for the format and comes out of the filter as speckle. A few very bright texels come out as glints on every bumpy surface. | `DiscCover` hides the discs from the capture. `copy_face` holds each texel under 16. Archway, 4K, TAA, RTX 4090: mean frame-to-frame change 0.24 to 0.08. | Worked around | `crates/bistro_demo/src/street_probe.rs` |
| B50 | Bevy takes only the camera's own components off an inactive camera's render entity (`extract_cameras`). What the render systems inserted for its view stays: main and depth textures, shadow maps, the view bind group, all held after the texture cache has let them go. The street probe's capture camera is off most of the time. | `release_idle_capture_view` takes them off while it is off; they are made again when it draws. | Worked around | `crates/bistro_demo/src/street_probe.rs` |
| B27 | A `LightProbe` is a box. The bistro's room and the street are not. | Three boxes indoors and three outdoors. | Worked around | `crates/bistro_demo/src/main.rs` (`spawn_interior_probe`); `street_probe.rs` |
| B28 | Sky light has no shadows. At full strength the atmosphere's sky light washed the scene out, and it filled the closed dining room with blue light. | `AtmosphereEnvironmentMapLight` at 0.35. Solid-colour probes in the dining room. | Worked around | `crates/bistro_demo/src/main.rs` (`setup`, `spawn_interior_probe`) |
| B29 | A captured cubemap's faces must be in Bevy's order: Bevy looks cubemaps up with Z turned round. | The `FACES` table. | Worked around | `crates/bistro_demo/src/street_probe.rs` |
| B30 | The demo's clouds are not in Bevy's sky light or sky-map reflections. | None. Cloud shade is off by default. | Open | `docs/bistro.md` ("Clouds") |
| B31 | Lamp emission is not scaled by the exposure. With auto exposure raising a dark picture, bloom at 0.12 laid a haze over the room. Auto exposure takes a second or two to settle. | Bloom is 0.04. | Worked around, part Open | `docs/bistro.md` |
| B32 | On double-sided materials Bevy flips the normal of a face seen from behind. 100,503 of the Bistro's triangles are wound against their normals. | Rewinding at load made no measurable difference and was not kept. | Open | `docs/remaining-work.md` |
| B33 | Bevy has no tessellation stage, and its parallax mapping needs a depth map per material. | None. The asset has no height maps. | Open | `docs/remaining-work.md` |

#### 10.2 Performance and scheduling

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B9  | Bevy does not re-export `wgpu::DeviceType` or `wgpu::Backend`. | The demo compares their `Debug` names (`"IntegratedGpu"`, `"Dx12"`). | Worked around | `crates/bistro_demo/src/main.rs` (`ScaleProfile::detect`, `direct_drawing`) |
| B36 | Bevy needs the first instance of an indirect draw in the shader. On DX12 that takes a command signature that also sets root constants, and Intel's driver takes about 0.1 ms per call. Each glass mesh is a call of its own: the glass pass took 8 ms on the Iris Xe. | `NoIndirectDrawing` on Intel DX12 only. Glass pass 8.0 to 1.4 ms, 15.8 to 21.1 FPS. | Worked around | `crates/bistro_demo/src/main.rs` (`direct_drawing`); `docs/bistro.md` |
| B37 | Two-phase occlusion culling costs more than it saves on the Iris Xe (15.7 against 16.0 FPS), and excludes direct drawing. | Off unless `BISTRO_OCCLUSION_CULLING=1`. | Worked around | `docs/perf-baseline-2026-12-05.md` |
| B38 | A scene's transforms and mesh bounds are propagated some frames after it is instanced. Meshes reach Solari's acceleration structure some frames after they are handed over. | Lamp lights are added 3 frames late. The AO reference waits 90 frames. | Worked around | `crates/bistro_demo/src/main.rs` (`add_pending_scene_lights`); `ao_reference.rs` |
| B39 | A new view's pipelines compile on first use. | The capture camera draws for 3 s before the first cubemap. The benchmark warms up for 12 s. | Worked around | `crates/bistro_demo/src/street_probe.rs`; `bench.rs` |
| B40 | A system takes at most 16 parameters. | Tuple and `SystemParam` groups. | Worked around | `docs/solari-denoising.md`; `crates/bistro_demo/src/settings.rs` |
| B41 | Bevy's default log filter (`wgpu=error`) hides wgpu's trace spans. | `RUST_LOG` is set for trace builds. | Worked around | `docs/bistro.md` ("Benchmark mode") |

#### 10.3 Presentation and benchmark

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B42 | `PresentMode::AutoVsync` picks `FifoRelaxed` where the driver offers it. On Vulkan a late frame is then shown at once and tears. | The demo presents with `Fifo`. `BISTRO_PRESENT=relaxed` is the earlier mode. | Worked around | `crates/bistro_demo/src/display.rs`; `wgpu-types` `surface.rs` |
| B43 | Vsync does not behave the same on Vulkan and DX12: Vulkan lets a late frame through, DX12 holds it. That cost the RX 6850M XT 17% of its benchmark average on DX12. | A benchmark presents without vsync. | Worked around | `crates/bistro_demo/src/bench.rs` |
| B48 | In-engine screenshots show rendered frames only, not generated ones. | `scripts/capture_screen.ps1` with `BISTRO_FRAMEGEN_DEBUG=only-generated`. | Open | `docs/bistro.md` |

#### 10.4 Solari in the demo

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| S12 | A translucent surface is drawn forward, where the sun and lamps light it without shadows. Next to ray-lit walls the hedges glowed. | Translucency is off under Solari. | Worked around | `crates/bistro_demo/src/main.rs` (`stage_translucency`) |
| S13 | Solari is not an AO component. | The AO reference pass traces its own rays in Solari's acceleration structure and tests alpha itself. | Re-implemented | `crates/bistro_demo/src/ao_reference.rs` |
| S14 | Shade is darker than in the rasterised picture: the sky light is traced and the light probe is not used. Without a denoiser the benchmark runs at 10 FPS (RX 6850M XT), 21 (RTX 3050 Ti) and 3 (A18 Pro). | None. | Open | `docs/bistro.md` |

### 11. The Bistro asset

Amazon Lumberyard Bistro in the qian-o glTF and KTX2 conversion. Changes to
the asset are stated in `assets/bistro/ATTRIBUTION.md`.

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| T1  | The KTX2 textures have mip level 0 only: shimmer at a distance and wasted bandwidth. | `bistro_texprep` rewrites each as BC7 with a full mip chain. Iris Xe: about 14.5 to 16 FPS. | Worked around | `crates/bistro_texprep/src/main.rs` |
| T2  | The normal maps hold X and Y only. Blue is 0 in every texel, so every normal pointed into its surface. | `complete_normals` rebuilds blue. | Worked around | `crates/bistro_texprep/src/main.rs` |
| T3  | The normal maps are DirectX-style (green down). | `flip_normal_map_y`. | Worked around | `crates/bistro_demo/src/main.rs` (`fix_scene_materials`) |
| T4  | The Specular maps are 16x16 constants for all but three materials: one roughness (0.74) for stone, wood, cloth and chrome, and an empty occlusion channel. | `finish` sets roughness and metalness by material kind. The values are typical, not the scene's lost ones. In testing. | Worked around | `crates/bistro_demo/src/main.rs` (`finish`) |
| T5  | Several materials are marked metal with a base colour darker than any metal. They showed as dark mirrors. | `finish` makes them painted iron. | Worked around | `crates/bistro_demo/src/main.rs` (`finish`) |
| T6  | The glass has a near-black base colour. The lamp glass has a black base colour. | Clear glass at 0.92. Opal lamp glass. | Worked around | `crates/bistro_demo/src/main.rs` (`fix_scene_materials`) |
| T7  | The source glTF has emissive lamp glass and no punctual lights, and the conversion drops most lamp emission. | The demo places point lights by material name and sets the emission. | Worked around | `crates/bistro_demo/src/main.rs` (`lamp_light_for_material`, `lamp_emissive`) |
| T8  | In seven of the eight `ElectricBox` meshes the positions were turned and the normals and tangents were not. | `repairNormals` rebuilds them in `BistroExterior.bin`. | Worked around | `scripts/prepare_bistro.js` |
| T9  | The dining room's file loads 9% too small and shifted, and holds a second copy of the bistro's building. | `interior_fit` and `drop_interior_shell`. | Worked around | `crates/bistro_demo/src/main.rs` |
| T10 | The fill-light file's seven spot lights point straight up. | Off by default. | Worked around | `docs/bistro.md` |
| T11 | The asset has no height or displacement maps. | None. | Open | `docs/remaining-work.md` |
| T12 | The source file contains authoring cameras. | They are despawned. | Worked around | `crates/bistro_demo/src/main.rs` (`fix_scene_materials`) |
| T13 | The scene is built about 1.6 times life size. | Cameras use the scene's eye height. | Worked around | `docs/bistro.md` |
| B20 | The glTF loader does not read the `KHR_texture_basisu` syntax, and reads the Bistro's packed map as `KHR_materials_specular`. | `prepare_bistro.js` rewrites the glTF to core texture sources and a `metallicRoughnessTexture`. | Worked around | `scripts/prepare_bistro.js` |
| W17 | wgpu rejects BC7 textures whose width or height is not a multiple of 4. The asset has 1x1 placeholders. | `prepare_bistro.js` replaces them with small PNGs. | Worked around | `scripts/prepare_bistro.js` |
| C1  | `basis-universal` 0.3.1 passes the row pitch of uncompressed output in blocks where basisu expects pixels. basisu then writes past the buffer. | `bistro_texprep` tells the wrapper the width is 4 times larger. | Worked around | `crates/bistro_texprep/src/main.rs` |

### 12. Written for the demo

| ID  | What | Why the existing one was not used | Where |
| --- | --- | --- | --- |
| R8  | Clouds | C3. | `crates/bistro_demo/src/clouds.rs` |
| R9  | Street reflection cubemap | B24. | `crates/bistro_demo/src/street_probe.rs` |
| R12 | Lamp point lights | T7. | `crates/bistro_demo/src/main.rs` (`add_pending_scene_lights`) |

### 13. Packaging the demo

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| K1  | In one `cargo build`, feature unification puts the demo's static DXC into the launcher (32 MB instead of 9 MB). | `xtask` runs two builds. | Worked around | `xtask/src/main.rs` |
| K3  | Bevy finds its assets through `CARGO_MANIFEST_DIR`, which for a workspace member is not the workspace root. | `configure_environment` sets it and `BEVY_ASSET_ROOT`. | Worked around | `crates/bistro_demo/src/cli.rs` |
| K5  | The package needs the Visual C++ runtime. | `copy_vc_runtime`. | Worked around | `xtask/src/main.rs` |
| K7  | Gatekeeper refuses an ad hoc signature on a downloaded copy. Notarisation has not been run. | Ad hoc signing by default, `--sign` for an identity. | Open | `docs/shipping.md` |
| K8  | `BistroExterior.bin` is 180 MB, over GitHub's 100 MB limit for a file outside LFS. | Git LFS for `.bin` and `.ktx2`. | Worked around | `CONTRIBUTING.md` |
