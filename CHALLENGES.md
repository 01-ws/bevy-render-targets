# Challenges

This file lists every place where a dependency, a vendor SDK, a driver, an
operating-system interface or the Bistro asset did not do what this workspace
needed. Each entry says what the workspace does about it. The list exists so
that each item can become an upstream report, an upstream patch, or a
documented local implementation.

Last checked 2026-12-12 against Bevy 0.20.1, wgpu 30 (`wgpu-hal` 30.0.2,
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
an AMD RX 6850M XT, an AMD BC-250, an NVIDIA RTX 3050 Ti, an NVIDIA RTX 4090
and an Apple A18 Pro.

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

The workspace replaces six crates through `[patch.crates-io]`. Each change is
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
- **Cause:** Bevy looks the window up by its `SurfaceData`, which the
  frame-generation takeover removes.
- **Change:** without `SurfaceData` the window's own size and
  `swap_chain_texture_view_format` are used.
- **Upstream:** none recorded.

#### P3. Reflection probes without parallax correction bend the lookup by the box's size

- **Where:** `bevy_pbr` 0.20.1 (`light_probe/environment_map.wesl`,
  `compute_cubemap_sample_dir`).
- **Symptom:** the reflection in the bistro's door glass was magnified about
  tenfold: leaves showed as blocks 10 to 15 pixels wide at 4K.
- **Cause:** the probe's inverse transform turns the ray in the case
  without parallax correction too. The transform includes the box's size (160
  by 72 by 3.8 m here) and rotation.
- **Change:** without parallax correction the ray keeps its world direction.
- **Upstream:** none recorded.

#### P4. Screen-space transmission reads depth at the wrong pixel in a view drawn below its textures' size

- **Where:** `bevy_pbr` 0.20.1 (`transmission.wesl`,
  `fetch_transmissive_background_non_rough`, `fetch_transmissive_background`).
- **Symptom:** under any upscaler, shop windows showed the environment map
  instead of the room behind the glass.
- **Cause:** the shader reads the depth prepass at
  `offset_position * view.viewport.zw`. That is the right pixel only while
  the view fills its textures.
- **Change:** the shader reads the depth at `offset_position` times the
  transmission texture's size.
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
- **Cause:** as P8. wgpu resets a pool without `RELEASE_RESOURCES`.
- **Change:** a recording past 64 command buffers continues on a
  `BigCommandPool` that the device lends out. One reset in 256 of each pool
  passes `RELEASE_RESOURCES` (`RELEASE_EVERY`). A pool then gives back the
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
  2560x1440 had 4-frame bursts of 33-54 ms against an 18 ms median. Under
  the tour's moving sky the 1% low was 24.5-27 FPS against 43 without the
  probe.
- **Cause:** `GeneratedEnvironmentMapLight` convolves the whole cubemap
  (radiance at every mip, and irradiance) in one frame, and does it again
  every frame the component stays.
- **Change:** the convolution is cut into items of at most 8 M sample-texels.
  An item is a mip level for a run of faces, a single face where a mip does
  not fit, or the irradiance pass. One item is dispatched a frame, and the
  previous filtered map stays bound until the new one is complete.
  `filter_frames(size)` says how many frames a map takes (18 for 1024^2).
  The settled result
  matches the one-frame filter within run-to-run noise. On the same tour:
  1% low 31.2-32.6, mean 59.2-59.6 against 54-55 FPS, and the filter is gone
  from the frame-time tail.
- **Upstream:** a candidate for Bevy, as time-sliced filtering of generated
  environment maps.

#### P13. Taking `AutoExposure` off a camera does not stop auto exposure

- **Where:** `bevy_post_process` 0.20.1 (`auto_exposure/buffers.rs`,
  `auto_exposure/mod.rs`).
- **Symptom:** with auto exposure switched off (the menu row,
  `BRT_AUTO_EXPOSURE`, or a capture plan's determinism mode), the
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
  counted once. Measured on the BC-250: Bar
  dE 1.228 to 1.024, FLIP 0.0747 to 0.0576, ceiling veil 8% to 3.7%;
  outdoors (camera 0) within the run-to-run floor. Creases stay lighter
  than the reference (the wall 0.877 against 0.727), as in every
  screen-space technique here. A fractional-width variant scored the same
  but counts overlapping bands twice; plain rounding left the weakest
  creases.
- **What was left, and found on 12 December 2026:** a thirty-second of the
  light off every open surface. The band's start was held to the last
  sector (31) and its end to 32. A band of no width at the top of the range
  therefore still marked that sector. A flat surface's own samples come to
  such a band on one side of every slice. The facade's test of occlusion
  against a known answer (`tests/ao.rs`) found it. An open wall with
  nothing within a metre of it kept 0.973 of its light under VBAO and 1.000
  under CORTAO, CACAO and HBAO. A band whose rounded end is not past its
  start marks nothing now: 0.992, on Vulkan and DX12 (RTX 4090). The Bar's
  ceiling has not been measured again.
- **Upstream:** a candidate for Bevy, with the measurement.

#### P15. A generated environment map's filter state outlives it

- **Where:** `bevy_pbr` 0.20.1 (`light_probe/generate.rs`, the
  `SyncComponent` target of `GeneratedEnvironmentMapLight`).
- **Symptom:** GPU memory stayed up after the street probe's filter was done.
  At a face of 2048 the intermediate cubemap alone is 256 MiB. The bind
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

#### P18. On DX12 a morphed mesh does not morph unless it is first in its slab

- **Where:** `bevy_pbr` 0.20.1 (`render/mesh.wesl` and
  `prepass/prepass.wesl`, `morph_vertex` and `morph_prev_vertex`;
  `render/forward_io.wesl` and `prepass/io.wesl`, `decompress_vertex`).
- **Symptom:** on DX12 a mesh with morph targets is drawn in its base shape
  whatever its weights, in the main pass, the prepass and the shadow pass.
  It therefore has no motion of its own in the motion vectors either. On
  Vulkan and Metal the same mesh morphs. Found on 12 December 2026 by the
  upscalers' test of what moves. That was the first time the test was given
  a morphed thing and the first time it ran on DX12 at all (W2). A panel
  taken across the picture by one morph target stayed at the left edge (RTX
  4090). A
  mesh that begins its vertex slab is not affected: there is nothing to
  subtract. Sponza's knight (48 morph targets) had been seen to move on
  DX12 before this, presumably for that reason; that was
  not checked.
- **Cause:** the morph shader finds the vertex's number within its mesh as
  `vertex.index - mesh[instance].first_vertex_index`. `vertex.index` is a
  copy of `@builtin(vertex_index)` that `decompress_vertex` made from the
  input struct it was handed. naga's HLSL backend adds the draw's base
  vertex to that builtin only where the entry point itself reads it
  (`is_fixed_function_input`). Inside a struct passed to another function
  it stays Direct3D's `SV_VertexID`, which does not include the base
  vertex. The subtraction then wraps, and the read of the morph targets
  lands in another mesh's or out of bounds. It is naga issue 2416, which
  Bevy already works around for `instance_index` in the same functions.
- **Change:** `morph_vertex` and `morph_prev_vertex` take the vertex index
  as an argument, and the entry points pass their own
  `vertex_no_morph.index`, as they pass `instance_index`. Checked on the
  RTX 4090: `a_morph_that_moves_leaves_nothing_behind` fails on DX12
  without the change (the panel at columns 0 to 38 of 320). With the change
  it passes (columns 194 to 241, as on Vulkan; FSR 3.1 and XeSS leave
  nothing behind it). On Vulkan it passes either way.
- **Upstream:** a Bevy bug report and fix, with the test's scene.

#### P19. Depth of field blurs the wrong part of an upscaled picture

- **Where:** `bevy_post_process` 0.20.1 (`dof/dof.wesl`,
  `calculate_circle_of_confusion`; `dof/mod.rs`).
- **Symptom:** with an upscaler on, what is out of focus is sharp, and a
  patch of the picture that has nothing to do with it is blurred. Found on
  12 December 2026, the first time depth of field was tried here at all
  (no scene uses it: `docs/coverage.md`), by
  `what_is_out_of_focus_stays_where_it_is`.
- **Cause:** the pass runs after the upscaler, on the whole picture, and
  reads the depth at the fragment's own pixel. A view with a
  `MainPassResolutionOverride` has its depth in the top-left corner of the
  texture. At half the size, the depth read is that of a point twice as far
  from the corner. It is the fault of P4 and P6 in a pass that runs after
  the upscale, where `View::viewport` does not help.
- **Change:** the pass's uniform carries the main pass's size as a share of
  the view's picture (`depth_share`; 1 without an override), and the shader
  reads the depth there. `scale_depth_of_field_to_main_pass` sets the share
  in the render world from the override and the camera's viewport. The test
  compares the picture with one at full resolution: 31.5 dB before, 38.3 dB
  after (RTX 4090, Vulkan, FSR 3.1 at Performance); its bar is 35.
- **Not looked at:** the bokeh mode; a camera with a viewport of its own.
- **Upstream:** a Bevy bug report and fix; it is the same for Bevy's own
  DLSS.

#### P20. Motion blur blurs nothing that moves in an upscaled picture

- **Where:** `bevy_post_process` 0.20.1 (`motion_blur/motion_blur.wesl`,
  `motion_blur/mod.rs`).
- **Symptom:** with an upscaler on, a thing that moves has sharp edges, as
  if motion blur were off. Found on 12 December 2026, the first time motion
  blur was tried here, by `what_moves_is_blurred_where_it_is`. A panel that
  crosses the picture six and a half pixels a frame has edges 6 columns
  wide at full resolution and 2 under FSR 3.1 at Performance. The 2 columns
  are the upscaler's own softening.
- **Cause:** as P19. The pass runs on the upscaled picture and reads the
  motion vectors and the depth across their whole textures, where an
  upscaled view has them in the top-left corner.
- **Change:** the pass's uniform carries the main pass's size as a share of
  the picture (`prepass_share`, in the place of the padding WebGL2 wanted).
  `scale_motion_blur_to_main_pass` sets it. The shader reads motion and
  depth there, half a pixel inside the corner where it samples. 8
  columns upscaled, 6 at full resolution (RTX 4090, Vulkan).
- **Upstream:** with P19.

#### P21. A fog volume is lit as if all of it lay between every point and the light

- **Where:** `bevy_pbr` 0.20.1 (`volumetric_fog/volumetric_fog.wesl`).
- **Symptom:** fog with depth is dark. A volume round the view, or the
  size of a room, dims what is behind it and shows no shaft of sun at any
  density. In the Classroom on 12 December 2026 the picture's mean went
  from 115 to 111 at a density of 0.06 and to 31 at 3, with nothing lit.
- **Cause:** the light that reaches a point of the fog is dimmed by
  `exp(-density * bounding_radius * (absorption + scattering))`. That is
  the fog in as much of the volume as its bounding sphere is across,
  wherever the point is and wherever the light comes from. More fog
  scatters more and is lit less. What a metre of it can send to the view is
  at most 0.35 divided by that radius, a hundredth in a volume 60 m across.
  Bevy's own default also loses as much light as it sends on (absorption
  0.3, scattering 0.3), where haze sends on nearly all of it.
- **Change:** the light is dimmed by the fog between the point and where a
  ray from it towards the light leaves the volume's box (`fog_towards`).
  For a lamp it is dimmed by no more than the way to the lamp. A point a
  metre inside a window is lit through a metre of fog.
  `bevy_render_targets` makes its fog with scattering 1 and absorption 0.05.
- **Not measured:** against anything. The Classroom shows a sunlit haze by
  its windows where it showed none; no test holds it.
- **Upstream:** a candidate for Bevy.

#### P22. A material with anisotropy is white wherever a lamp reaches it

- **Where:** `bevy_pbr` 0.20.1 (`render/pbr_fragment.wesl`, where the
  anisotropy's tangent and bitangent are set; `render/pbr_lighting.wesl`,
  `specular_anisotropy`).
- **Symptom:** brushed metal (`anisotropy_strength` above 0, or
  `KHR_materials_anisotropy` in a scene file) is hard patches of white and
  black: white where a lamp reaches it, whatever the lamp. Found on 12
  December 2026 in the internal test scene, the first scene here with such a material,
  and reproduced with Bevy's own sphere and generated tangents.
- **Cause:** two, either enough. The block that works out the direction of
  the brushing is inside the one that is left out when a view has a normal
  prepass (`LOAD_PREPASS_NORMALS`). Every camera with ambient occlusion
  has one. The block is also under `PBR_ANISOTROPY_TEXTURE_SUPPORTED`,
  which only the `pbr_anisotropy_texture` cargo feature defines (off by
  default), though
  only its middle has to do with a texture. The lighting is under
  `STANDARD_MATERIAL_ANISOTROPY` alone. Without the feature the tangent and
  the bitangent are zero, and the distribution function divides by their
  parts of the half vector: about twenty over the fourth power of N.H.
- **Change:** the block is under `VERTEX_TANGENTS` and
  `STANDARD_MATERIAL_ANISOTROPY`; only the texture's part is under the
  texture's feature. With a normal prepass the direction is worked out
  after it, from the mesh's own normal and tangent.
  `brushed_metal_is_not_white` (`bevy_upscalers/tests/app.rs`), with and
  without a normal prepass: an eighth of its picture was white, and a
  hundredth is. The test scene's brushed balls have rings and arcs of
  highlight where they were black and white.
- **Not done:** a mesh without tangents has the same zero frame. With a
  normal prepass an anisotropy texture is not read, and a clear coat's own
  normal map is left out the same way (not looked at).
- **Upstream:** a Bevy bug report and fix.

#### P23. A deferred material in a view without a deferred prepass panics

- **Where:** `bevy_pbr` 0.20.1 (`prepass/mod.rs`, `queue_prepass_material_meshes`;
  `material.rs`, `queue_material_meshes`).
- **Symptom:** turning Solari on panicked at once (`unwrap()` on a `None`
  alpha-mask deferred phase) in any scene with a second camera, such as a
  reflection probe's capture camera. Found on 14 December 2026.
- **Cause:** Solari makes every material deferred. The prepass queue chose
  the deferred phase from the material alone and unwrapped it, but
  `specialize_prepass_material_meshes` gives a view a deferred phase only
  when the view has `DeferredPrepass`. A camera with only a depth or normal
  prepass has none. The main-pass queue likewise skipped a deferred material
  in every view, so such a view drew nothing of it.
- **Change:** a mesh goes into the deferred phase only when its material is
  deferred and the view has that phase; otherwise it goes into the view's
  forward prepass phase. The main pass skips a deferred material only in a
  view with a `DeferredPrepass`, and draws it forward elsewhere. Solari runs
  in every scene; a second camera draws its view.
- **Upstream:** a Bevy bug report and fix.

#### P24. DXC reads a shader name with a colon as a file that is not there

- **Where:** `wgpu-hal` 30.0.2 (`dx12/shader_compilation.rs`, `compile_dxc`).
- **Symptom:** with `bevy_hanabi` (the effects of `bevy_render_vfx`) every
  DX12 run failed at start, on every GPU: `DXC compile error: error reading
  'hanabi:shader:utils'` for `hanabi:compute_pipeline:zero_buffer`. Found on
  15 December 2026 by the fleet (RTX 3050 Ti and Iris Xe, DX12) and
  reproduced on the RTX 4090.
- **Cause:** wgpu gives DXC the shader module's label as the main file's
  name. Windows reads `name:rest` as a file's alternate data stream, and DXC
  went looking for a file that does not exist. Vulkan and Metal do not use the
  name.
- **Change:** the characters a Windows file name cannot have (`: * ? " < > |`)
  become `_` in the name given to DXC. The name only labels messages and debug
  information. Dragon Graveyard, with effects, runs on DX12 again (RTX 4090,
  88 fps).
- **Upstream:** a wgpu bug report and fix.

#### P25. Solari builds and keeps an acceleration structure for every mesh, and prepares one twice

- **Where:** `bevy_solari` 0.20.1 (`scene/blas.rs`, `prepare_raytracing_blas`).
- **Symptom:** with Solari off, every scene's BLAS was built and kept: on the
  RTX 4090, Dragon Graveyard then Megastructure then Dragon Graveyard left
  1,423, 1,980 and 1,981 MiB of `rest`. Beach House quit on the RTX 4090
  and the RTX 3050 Ti with `Blas::prepare_compact_async: Compaction is
  already being prepared` when its meshes were sent to the GPU twice.
  Found on 15 December 2026 (S16, S17).
- **Cause:** a BLAS was built for every mesh that could be traced, whether or
  not an instance traced it, and a retired one is freed only after two TLAS
  builds, which never come while nothing is traced. Each time a mesh was sent
  to the GPU its new BLAS was queued for compaction and the old entry stayed,
  so one BLAS could be prepared for compaction twice.
- **Change:** a BLAS for each mesh an instance of the raytracing scene uses,
  built when it is first used (Solari switched on later included) and retired
  when no instance uses it; the compaction queue holds one entry per BLAS.
  The same switch now leaves 1,027, 1,137 and 1,076 MiB of `rest` (49 MiB
  more on the way back, against 558). Beach House with Solari ran twice
  without an error, and Solari's Dragon Graveyard, Megastructure, Dragon
  Graveyard switch too. Tests in `blas.rs`.
- **Upstream:** a pull request to `bevy_solari`. Another project met the
  retention (PVCPC/delirium-physics#41) and another engine the crash
  (Renzora's r1-alpha8 notes); neither is reported upstream.

#### P26. An entity specialized before its mesh is ready is never drawn

- **Where:** `bevy_pbr` 0.20.1 (`material.rs` `specialize_material_meshes`,
  `prepass/mod.rs`, `render/light.rs` `specialize_shadows`, `wireframe.rs`).
- **Symptom:** with meshes put off to later frames (`RenderAssetBytesPerFrame`)
  the terrain chunks and the sea of Beach House were not drawn. Found on
  15 December 2026 (B55).
- **Cause:** an entity whose `RenderMesh` was not prepared yet was skipped
  and, unlike one whose material was not ready, not put back in the view's
  pending queue, so it was never specialized again.
- **Change:** the backport of bevyengine/bevy#25815 (merged into Bevy's main on
  5 October 2026, after 0.20.1): the entity goes back in the pending queue in
  the main, prepass, shadow and wireframe specializers. With only meshes put
  off, Beach House draws whole. (#25815 also covers 2D materials in
  `bevy_sprite_render`, not patched here.)
- **Upstream:** fixed in bevyengine/bevy#25815; the patch goes when Bevy releases
  it.

#### P27. A mesh slab keeps the size a scene that left gave it

- **Where:** `bevy_render` 0.20.1 (`slab_allocator.rs`, the general slabs of the
  mesh allocator).
- **Symptom:** after a switch from Megastructure to Dragon Graveyard and back,
  the mesh buffers were 79-81 MiB against 7 MiB the first time, on Vulkan
  (BC-250) and Metal (A18 Pro) alike. Found on 16 December 2026 (memory-4).
- **Cause:** a general slab grows to fit what is put in it and is given back
  only when it is empty; one that kept a small mesh while a large scene came
  and went kept the large scene's size. Searched in Bevy's issues and pull
  requests on 16 December 2026: not reported.
- **Change:** a slab that something was freed from and that uses a quarter of
  its buffer or less is reallocated at twice what it uses (never under
  `min_slab_size`), through the same path as growth, so its meshes are
  reported moved. 7 MiB the second time on an RTX 4090, raster and Solari.
- **Upstream:** to report, with the patch as a pull request.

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
| B10 | `WGPU_ADAPTER_NAME` falls back to Bevy's own pick without an error when the name is not found. | `validate.ps1` fails and `bench.ps1` warns when the logged adapter differs. | Worked around | `docs/validation-matrix-2026-12-04.md` (removed); `scripts/validate.ps1` |
| B11 | Cameras that are equal in target, format and MSAA share their main textures, so their usages must stay equal. | `prepare_upscalers` adds `STORAGE_BINDING` to every camera with the same key. | Worked around | `crates/bevy_upscalers/src/upscaling.rs` |
| B49 | OpenGL is not built: Bevy's wgpu has no `gles` feature here, so `WGPU_BACKEND=gl` finds no adapter and Bevy panics with "Unable to find a GPU". With `gles` on (tried on the BC-250, Mesa 26.3.1) the adapter is found. Then the frame-generation inputs fail validation (`Rg16Float` storage textures are not writable there, `crates/bevy_upscalers/src/inputs.rs`). With those skipped the GL surface offers no present mode (`patches/bevy_render/src/view/window/mod.rs`). | The demo refuses a `WGPU_BACKEND` this build lacks, with this ID, instead of panicking. GL support would need all three. | Open | validation run 2026-12-09, AMD BC-250 on Linux (Mesa 26.3.1) |

#### 2.3 Ambient occlusion

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B12 | Bevy ships one AO technique (`ScreenSpaceAmbientOcclusion`, VBAO) and its PBR shaders have no input for another. | The camera keeps the SSAO component. `prepare_ambient_bridge` and its CACAO and HBAO forms replace the SSAO texture before `prepare_mesh_view_bind_groups`. | Worked around | `crates/bevy_render_targets/src/ao.rs` |
| B13 | `prepare_ssao_pipelines` adds `SsaoPipelineId` again every frame, and `Commands` are flushed after `Core3d`. | `disable_builtin_ssao` is an exclusive system. | Worked around | `crates/bevy_render_targets/src/ao.rs` |
| B14 | Bevy still creates the SSAO textures and bind groups for the bridged view. | None. A bridge resource of its own is planned. | Open | `crates/bevy_render_targets/src/lib.rs` (ambient bridge) |
| B16 | The normal prepass holds shading normals. A normal that faces away from the viewer made CORTAO write a black pixel. A normal map can make a flat wall occlude itself in CACAO. | CORTAO mirrors such a normal (`toward_viewer`). The CACAO case is accepted. | Worked around (CORTAO), Open (CACAO) | `src/shaders/cortao_main.wgsl`; `docs/cacao.md` |
| B17 | VBAO has no WebGPU support. On the RX 6850M XT with DX12 it is the most expensive AO (1.54 ms against 1.05 ms on Vulkan). | Capability flag. CACAO is the cheaper choice there. | Open | `docs/support_matrix.md`; `docs/perf-baseline-2026-12-05.md` (removed) |
| B53 | The four AO techniques had never been held against an answer that is known: only against each other, against a ray-traced picture of the Bistro, and by eye. | `crates/bevy_render_targets/tests/ao.rs`: a grey folded screen with sides at right angles, where the light a point keeps can be written down. It is a half at the crease, 0.854 at the ridge and 0.707 over a side. As Bevy shows it on a grey of 0.2: 0.551, 0.876, 0.746. Over a side, on the RTX 4090 under Vulkan and DX12: CORTAO 0.704, HBAO 0.773, VBAO 0.845, CACAO 0.88 to 0.89. CORTAO is 0.04 too dark and the nearest; CACAO keeps half the occlusion there is. Open wall is at 1.000 under three of them and 0.992 under VBAO (P14). The test's bounds are wide (0.2 either side over a side, 0.985 on open wall, a crease darker than a ridge). It is there for the numbers and for the technique that stops occluding. | Worked around (measured, not corrected) | `crates/bevy_render_targets/tests/ao.rs` |
| B51 | Bevy gives most of the occlusion back on a light surface. `ssao_multibounce` turns a visibility of 0.5 into 0.90 on white and 0.55 on a grey of 0.2 (the light that goes to and fro in a crease). VBAO takes what it cannot see the back of for a thing 0.25 m thick. A right-angled crease in a white surface came out two or three steps of an 8-bit picture darker. That is by design, and it is what a test of ambient occlusion on white measures. Until 12 December 2026 the upscalers' test `ambient_occlusion_stays_where_it_is` summed the rounding of its picture (rings of one step, from the coarser prepass normal that comes with SSAO). It passed or failed by which Bevy features were built in (0.24 "wrong" without `dfg_lut`, 0.48 to 0.54 with). | The test's scene is a grey (0.2) folded screen, where the creases are 0.03 of the picture; what is under 2.5 steps is not counted. FSR 3.1 at Performance then has 0.17 of the occlusion elsewhere and 0.89 of its amount, on Vulkan and DX12 (RTX 4090). | Worked around | `crates/bevy_upscalers/tests/app.rs` (`ambient_occlusion_stays_where_it_is`); `bevy_pbr` `ssao/utils.wesl` (`ssao_multibounce`) |

#### 2.4 Output and sky

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B34 | HDR display output is not in Bevy 0.20. | None. The upscalers' HDR paths wait for it. | Open | `docs/remaining-work.md` |
| B54 | Bevy's colour grading has a contrast for shadows, midtones and highlights, and it is `0.5 + (colour - 0.5) * contrast` on the scene's light before tone mapping. It turns about a half in linear light, where a picture's middle is nearer 0.18 and a lamp-lit scene's is far below. A contrast of 1.05 takes 0.025 off every value, and what is darker than that goes below nothing, to black. The internal test scene at night: the picture's mean from 82 to 34, everything outside the lamps' pools black. | `bevy_render_targets`' grade (`CameraEffects::grade`, a pack's `[effects.grade]`) has temperature, tint and saturation and no contrast. A contrast that turns about the picture's middle after tone mapping wants a pass of its own. | Open | `crates/bevy_render_targets/src/effects.rs` (`Grade`); `bevy_core_pipeline` `tonemapping.wesl` |
| B55 | `RenderAssetBytesPerFrame` puts off to a later frame what is over its bytes. Beach House under a 256 MiB cap (RTX 4090, RTX 3050 Ti, Iris Xe): the terrain, palm crowns or sea missing, materials drawn with wrong textures, a different part each run. Two faults. A mesh put off: its entities were never specialized again, so never drawn; known upstream and fixed after 0.20.1 (bevyengine/bevy#25815). A texture put off (bisected 2026-12-16: deferring textures alone breaks the palm crowns and the rocks, deferring meshes alone does not): cause not found; not bevyengine/bevy#25956 (its material-binding fix backported changed nothing), not the GPU-driven path (the same with direct drawing), not a material uniform built without its normal map. | Meshes: the #25815 fix backported (P26). Textures: none; the demo sets no cap, as alpha-0.2.0 did not. | Open | `bevy_pbr` `material.rs`, `prepass/mod.rs`, `render/light.rs`, `wireframe.rs` (P26); textures: not found |
| B56 | A labelled part of a file (`scene.gltf#Scene0`) asked for apart from its file starts a load of its own, so a file asked for both ways is loaded twice and its meshes put in again in place. Known upstream: bevyengine/bevy#21878, and the TODO naming bevyengine/bevy#10549 in `bevy_asset`'s `load_internal`. | The demo asks for the scene only; the readiness waits on it (its load state follows the whole file, textures included). | Worked around (known upstream) | `crates/demo/src/main.rs` (`load_scene`) |
| B52 | Bevy does not say what auto exposure did to the picture: its state is in a GPU buffer, and it is applied after an upscaler has run. An upscaler that judges by the level of its input (XeSS: X8) cannot be told the exposure the picture is shown at from stock Bevy. | The workspace's patched `bevy_post_process` reads it back (`AutoExposureReadings`, written for metered capture plans), and the demo hands it on as `UpscalingExposure` each frame. The facade has no way to do the same without that patch. | Patched for the demo, Open for the facade | `patches/README.md` ("Reading what auto exposure reached"); `crates/demo/src/main.rs` (`hand_exposure_to_upscaler`) |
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
| W2  | On DX12 wgpu exposes `SUBGROUP` only with DXC. FXC cannot compile FSR 3.1's subgroup shaders. Until 12 December 2026 the upscalers' own GPU tests were built without DXC and asked for FSR's features before anything else. On DX12 every one of them was therefore skipped, and a skip counts as a pass: nothing of this crate had been tested on DX12, with any technique. | The `dxc` feature links Bevy's static DXC, or the app ships `dxcompiler.dll`. The tests have static DXC as a dev-dependency (Bevy's `statically-linked-dxc`, wgpu's `static-dxc`). The tests of what moves ask only for a GPU (`any_gpu`), so XeSS and FSR 4 are tried where FSR 3.1 does not run. | Worked around | `crates/bevy_upscalers/src/fsr/mod.rs`; `docs/shipping.md` |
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
| W16 | FSR 3.1's shaders meet these WGSL and wgpu limits. A subgroup size cannot be forced. A texture atomic's previous value cannot be returned. There is no equivalent of `globallycoherent`. Unused mip views cannot alias a written mip. A binding's dimension must match its texture's. On Metal: no read-write `Rg16Sint` or `Rg32Float` storage, and texture atomics only on textures created for them. | Each is handled in the backend. | Worked around | `crates/bevy_upscalers/src/fsr/backend.rs` |
| W18 | sRGB formats have no storage binding. | Frames are `Rgba8Unorm` with an sRGB view. | Worked around | `crates/bevy_upscalers/src/present/mod.rs` |
| W19 | Apple GPUs have no timestamp queries inside passes. | None. No per-pass GPU timings on Metal. | Open | `docs/remaining-work.md` |
| W20 | The same GPU has different names on DX12 and Vulkan, and the driver version sits in a different `AdapterInfo` field. AMD's Vulkan driver reports its trademark sign as "T". | The launcher merges GPUs by PCI id and reads the version per API. The demo cleans the name. | Worked around | `crates/bevy_render_launcher/src/lib.rs`; `crates/demo/src/main.rs` |
| W21 | wgpu has no D3D11 backend. WebGL2 has no compute shaders. | None. | Open | `README.md` |
| W22 | wgpu has no safe API for a device's memory: `AdapterInfo` has no size, and nothing reports the driver's budget or the process's use. `MemoryBudgetThresholds` (wgpu 25 and later) only makes an allocation past a share of the budget fail with `OutOfMemory`, which Bevy's default `RenderErrorHandler` turns into a quit. Nothing lets an application refuse a feature before it allocates. On DX12 the budget is on the adapter: a D3D12 device is no `IDXGIDevice`. | `gpu_memory::query` reads `VK_EXT_memory_budget`, `IDXGIAdapter3::QueryVideoMemoryInfo` and Metal's working set through `as_hal`, twice a second; the memory gate refuses a heavy feature that would not fit (`docs/gpu-memory.md`). | Worked around | `crates/bevy_render_targets/src/gpu_memory/query.rs` |
| W34 | On Metal a shader stage has 16 directly bound samplers on every Apple GPU (Apple's feature-set tables: "maximum number of entries in the sampler state argument table, per graphics or kernel function" is 16), and wgpu reports that as `max_samplers_per_shader_stage`. Samplers reached through argument buffers are far more (A14: 996; A17, A18, M3 and later: 500 K): wgpu reaches those through binding arrays, which Bevy's bindless materials use. A material that is not bindless takes a direct slot for every sampler, and the view's own. `bevy_textures`' `TexturedMaterial` was not bindless: with every texture feature of the demo on and the detail normal map added on 2026-12-15, its `pbr_opaque_mesh_pipeline` asked for 17 fragment samplers, and the demo quit on an Apple A18 Pro (`Too many bindings of type Samplers ... limit is 16, count was 17`). Desktop GPUs allow thousands, so only Metal showed it. | `TexturedMaterial` is drawn bindless wherever `StandardMaterial` is, so its textures go through the argument buffer; the direct path stays for devices without binding arrays. `BEVY_RENDER_TARGETS_MAX_SAMPLERS=16` holds any GPU to Metal's limit, and a GPU test renders a `TexturedMaterial` with every texture feature at that limit, so a material that outgrows it fails on every machine, not only on a Mac. (The first stopgap, the demo without transmission textures, is undone.) With the transmission textures back, a `StandardMaterial` drawn directly takes 16 fragment samplers on its own, so every other extension of it that was not bindless and had a sampler of its own was 17 too: the terrain's `Ground` and the water's `WaterSurface` (a pack with a `[terrain]` or `[[water]]`, Dragon Graveyard among them, did not open on a Mac, in alpha-0.2.0 too). Every extension of `StandardMaterial` here is now bindless where it is (`Laying`, `Ground`, `WaterSurface`, `WhiteWater`, `Sway`), each with a test that keeps it so; the water's grid of 32-bit floats is kept as the bytes of `Rgba8Unorm` texels so it fits Bevy's binding arrays on every backend. Bevy's own forward-decal extension adds no sampler. | Worked around | `crates/bevy_textures/src/lib.rs`; `crates/bevy_terrain2/src/lib.rs`; `crates/bevy_water2/src/lib.rs`; `crates/bevy_vegetation/src/lib.rs`; `crates/bevy_render_targets/src/lib.rs` (`constrained_limits`) |

### 4. `bevy_solari` 0.20.1

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| S1  | Solari has no denoiser of its own. | Selectable denoisers: SVGF (R4), DLSS Ray Reconstruction, the MetalFX denoiser. | Re-implemented | `crates/bevy_render_targets/src/denoiser.rs` |
| S2  | Point and spot lights light nothing. Emission is read as radiance times the camera's exposure. | The demo multiplies lamp emission by 2000 and shop signs by 150 while Solari runs. | Worked around | `crates/demo/src/main.rs` (`stage_lamps`). Upstream: Bevy PR 25913 |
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
| S16 | `bevy_solari` queues a mesh's acceleration structure for compaction each time the mesh is sent to the GPU. A mesh sent again before its first entry is served is prepared for compaction twice, and wgpu's validation quits the app (`Blas::prepare_compact_async: Compaction is already being prepared`). Met by another engine when meshes are rebuilt quickly (Renzora Engine's r1-alpha8 notes); not reported upstream (searched 2026-12-15). | The compaction queue holds one entry per BLAS (P25). | Patched | `bevy_solari` `scene/blas.rs` |
| S17 | `bevy_solari`'s scene plugin builds an acceleration structure (BLAS) for every mesh it could trace, whether or not any camera traces, and frees a replaced or unused one only after the scene's TLAS has been built twice, which never happens while no camera traces. Every scene's BLAS are built and kept while Solari is off: on Dragon Graveyard about 150 MiB of `rest` on the RTX 4090, and the switch back to it 558 MiB of growth against 375 without them. Reported by another project (PVCPC/delirium-physics#41, a fix not merged there); not reported upstream (searched 2026-12-15). | BLAS for the meshes the raytracing scene uses, retired when none uses them (P25). | Patched | `bevy_solari` `scene/blas.rs`, `scene/binder/tlas.rs` |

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
| A14 | Only DLSS provisions its runtime when it is built (`auto-install`). The FSR 4 runtime (`amd_fidelityfx_upscaler_dx12.dll` and its loader) is not. A fresh clone builds and runs without it, and every FSR 4 cell then reports `FSR 4 runtime not found` as *unavailable*, which is not a failure. A whole benchmark matrix passes without FSR 4 ever running: on 2026-12-09 the test machines' Windows checkout had not run it on any GPU. | Provisioned at build time, as DLSS is: `bevy_render_targets`' `fsr4` feature (on in the demo's default build) turns on `bevy_upscalers/auto-install`. On Windows x64 its build script downloads the pinned FSR SDK 2.4.0 tag archive, takes out only the two DLLs, checks their SHA-256 and caches them in `<target>/vendor-runtimes/FidelityFX-SDK-2.4.0/`. `find_dll` looks there last (after `BEVY_RENDER_TARGETS_FSR4_DLL`, the executable's folder, the current folder and `target/runtime`), from the executable's position, and loads the files only when they hash to the pins. A runtime that is still not found is `FrameGenError::RuntimeMissing`, carried as `UpscalerStatus::fsr4_runtime_missing` / `UpscalerReasons::runtime_missing`. The benchmark reports it as `upscaler_failed` with `upscaler_missing_runtime: true`, not as `upscaler_unavailable`. `cargo xtask dist` takes the DLLs from the cache too. Not yet run on a test-machine GPU. | Worked around | 2026-12-09; `crates/bevy_upscalers/build.rs`, `crates/bevy_upscalers/src/runtime_dll.rs`, `docs/fsr4.md` |

#### 5.3 Intel XeSS (SDK 3.0.2)

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| X1  | XeSS on Vulkan needs a core feature wgpu never enables, and two feature structs wgpu does not chain. | P7 and W11. | Patched | `crates/bevy_upscalers/src/xess/vulkan.rs` |
| X2  | XeSS 3.0.2 refuses an Intel driver it does not support (`XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`, seen with 31.0.101.3962). | The result code becomes a hint. Driver 32.0.101.7095 is accepted. | Worked around | `docs/xess.md` |
| X3  | `xessGetVersion` reports 2.0.2 for the 3.0.2 SDK's runtime. | Logs and benchmark lines carry the runtime's value. | Open | `docs/xess.md` |
| X4  | XeSS leaves pipelines and descriptor sets bound. | Own DX12 list and own Vulkan command buffer. | Worked around | `crates/bevy_upscalers/src/xess/vulkan.rs` (`record`) |
| X6  | Intel ships no XeSS runtime outside Windows. | None. | Open | `crates/bevy_upscalers/src/lib.rs` |
| X7  | As A14, for `libxess.dll`: a clone without the staged runtime reports every XeSS cell, on DX12 and Vulkan, as *unavailable* (`XeSS runtime not found`). XeSS on Vulkan (added 2026-12-05) had therefore never run on the test machines. | As A14: the `xess` feature provisions the pinned XeSS SDK 3.0.2 archive (its SHA-256 and `bin/libxess.dll`'s checked) into `<target>/vendor-runtimes/XeSS_SDK_3.0.2/`. `find_dll` looks there last and loads it only when it hashes to the pin. A runtime still not found is reported as a failure (`UpscalerStatus::xess_runtime_missing`, `upscaler_failed` + `upscaler_missing_runtime`), not as unavailable. Not yet run on a test-machine GPU. | Worked around | 2026-12-09; `crates/bevy_upscalers/build.rs`, `docs/xess.md` |
| X8  | XeSS leaves a second outline behind fast things where DLSS and FSR 3.1 leave none. It does so on every machine that runs it (RTX 4090, RTX 3050 Ti on Vulkan and DX12, Iris Xe). It grows with the level of the colour XeSS is given: at the internal test scene's moving carts, three copies at four times the level, one faint at once, gone at an eighth. This workspace gave it no exposure at all until 12 December 2026 (every other upscaler was set to find it). The colour it gets is before auto exposure: 1.2 stops brighter than what is shown at the carts. | `XESS_INIT_FLAG_ENABLE_AUTOEXPOSURE`, or, where the application says what the picture is shown at (`UpscalingExposure`), that as XeSS's `exposureScale`. XeSS's own auto exposure changes nothing that can be measured (2.26 against 2.44). The shown exposure makes the outline very faint at 60 frames a second and not there to see at a few hundred. What is left is XeSS's. In the test of what moves the darkest column behind a panel is 0.5 to 1.7% of the wall's level at Quality and 2.6 to 7.6% at Performance (RTX 4090, Vulkan and DX12; up to 8.5% on the RTX 3050 Ti). FSR 3.1 and MetalFX have 0.0%. XeSS's figure differs by a factor of two between runs. The test's bound is 10%. | Worked around, part Open | `crates/bevy_upscalers/src/xess.rs`; `docs/xess.md` ("Exposure"); `crates/bevy_upscalers/tests/app.rs` (`what_moves`) |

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
| C3  | No AO or cloud crate on crates.io fits. `bevy-volumetric-clouds` 0.2.0 targets Bevy 0.18 and replaces the sky. `bevy_weather` 0.2.0 and `bevy_atmos` target 0.19. `bevy_elements` 0.8.1 is a whole environment system. `gtao-pass-wgpu` 0.1.1 is a raw wgpu pass. | CACAO, HBAO and the clouds are written here (R2, R3, R8). | Re-implemented | `docs/targets.md` |
| C4  | NVIDIA HBAO+ 4.0 is a binary for DX11 and DX12 only. | HBAO is written from the 2008 paper (R3). | Re-implemented | `docs/targets.md`; `docs/hbao.md` |
| C5  | Other denoisers do not fit: AMD FSR Ray Regeneration needs an RX 9000 GPU and DX12, NVIDIA NRD's licence forbids an open-source port, Intel OIDN is not real-time. | SVGF is written here (R4). | Re-implemented | `docs/solari-denoising.md` |
| C6  | Recorded in the presenter's code and not seen in this project. With Hyprland 0.56 and Mesa 26.2 the compositor stops giving images back for seconds after a present-mode switch with frames queued. | A 60 ms drain before the switch. | Worked around | `crates/bevy_upscalers/src/present/thread.rs` |

### 6. Drivers and operating systems

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| D2  | AMD's DX12 driver runs out of kernel memory with wgpu's command allocators. Intel's Vulkan driver runs out of memory with wgpu's command pools. | P8 and P9. | Patched | `patches/README.md` |
| D3  | Intel's DX12 driver takes about 0.1 ms per indirect draw with a first instance, and about 0.1 ms to create or release a committed buffer. | B36 and P10. | Worked around, Patched | `docs/perf-baseline-2026-12-05.md` (removed) |
| D4  | The Iris Xe has no ray queries. | No Solari there. | Open | `docs/demo.md` |
| D7  | With Windows Graphics Tools installed, a dev build on DX12 loads the D3D12 debug layer: 30 instead of 72 FPS on the RX 6850M XT. | `WGPU_VALIDATION=0` for timing. | Worked around | `docs/demo.md` ("Measuring") |
| D8  | Some Vulkan drivers do not survive instances created at the same time. | Test apps are built one at a time. | Worked around | `crates/bevy_upscalers/tests/common/scene.rs` |
| D9  | Git for Windows puts GNU `tar` first on `PATH`. It reads neither zips nor `C:\` paths. `powershell -File` passes a comma list as one string. | Scripts call `System32\tar.exe` by path and split lists themselves. | Worked around | `scripts/fetch_vendor_sdks.ps1` |
| D10 | Windows editors and PowerShell 5 write a byte-order mark into `launcher.toml`. | `LauncherConfig::load` trims it. | Worked around | `crates/bevy_render_launcher/src/lib.rs` |
| D11 | A launcher that spawns the game and quits loses the Dock entry on macOS. Nothing may be written into a signed application bundle. | The launcher uses `exec`. Screenshots go to `~/Pictures/brt-demo`. | Worked around | `crates/bevy_render_launcher/src/lib.rs`; `crates/demo/src/bench.rs` |
| D12 | macOS coalesces the timers of a thread that has not opted out. A sleep of 8 ms came back 20 to 60 ms late on the A18 Pro, whatever the thread's QoS class and in the foreground too. The present thread's sleep missed its deadline and a frame went out late (`present::pacing::tests::sleeping_hits_the_deadline` failed every run). Latency QoS tier 0 measured as late as setting no policy. | The present thread sets `THREAD_LATENCY_QOS_POLICY` to tier 5 once (an 8 ms sleep then overruns by about 2 ms) and spins the last 3 ms of each wait on macOS. | Worked around | `crates/bevy_upscalers/src/present/pacing.rs` |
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
| K4  | The vendor SDKs' licences forbid passing the SDKs on. | `vendor/` is ignored by git. A script downloads the DLLs, and a missing one only switches that upscaler off. | Worked around | `vendor/README.md`; `scripts/fetch_vendor_sdks.ps1` |
| K6  | A release with the DLSS runtimes needs NVIDIA's developer licence and the app's own project id. | None. | Open | `docs/remaining-work.md` |
| K9  | The licence texts of about 620 crates are not collected into the package. | None. | Open | `docs/remaining-work.md` |
| K10 | Patents: SVGF (US 10,600,167 B2) and HBAO (US 8,878,849 B2). | None. An open decision before a release. | Open | `docs/remaining-work.md` |
| K11 | macOS has Metal only: Vulkan there needs MoltenVK. MetalFX needs macOS 13, its denoiser macOS 26. | The launcher drops Vulkan on Apple. | Open | `crates/bevy_render_launcher/src/lib.rs` |
| K12 | Linux is untested. The vendor-DLL step is Windows only. | None. | Open | `docs/remaining-work.md` |
| K13 | WebGPU is implemented and not tested. | None. | Open | `README.md` |
| K14 | A crate's own tests are built with the Bevy features that crate names, and an application with every feature anything in the workspace names (Cargo unifies them). `cargo test -p bevy_upscalers` had no `dfg_lut`, which every application has and which changes how ambient light falls on a flat wall; `cargo test --workspace` has it. On 12 December 2026 two tests of the upscalers failed in every workspace build on every test machine and passed in the crate's own. They were first taken for a matter of test order. DLSS was in no test either way: it exists only for an application that names itself to NVIDIA, and the test harness did not. | The upscalers' dev-dependencies name what applications have (`dfg_lut`, `morph`, `statically-linked-dxc`); the tests of what moves light nothing; the harness gives DLSS a project id. The test machines run `--workspace`; the development machine runs both. | Worked around | `crates/bevy_upscalers/Cargo.toml`; `crates/bevy_upscalers/tests/app.rs` (`Observed::with_everything`) |
| K15 | A picture read back from the GPU (`Readback`) is from some frames ago, and how many is the machine's business. It was two on a quiet RTX 4090, fifteen and then more than thirty with a game running beside the tests. The tests of what moves took "the picture after thirty steps" and held the panel's place against the place it had with no upscaler, to within three steps. Under load four of five failed for every technique on 12 December 2026 (the panel 100 columns from where it was, no blur on a blurred panel). The panel's bars were compared with those of another step, which are other bars: a step is seven and a quarter columns. On a quiet machine the same slack hid a frame's lateness. | A marker as wide as the panel goes as it goes. A second camera on the same target that nothing upscales draws it over the picture. A readback of the test's own keeps the first picture that shows the marker at step 30. Every picture judged is of the same frame; the panel must be within three columns of its marker. | Worked around | `crates/bevy_upscalers/tests/app.rs` (`mark`, `Marker::cross`) |

### 9. Observed, cause not established

These need more work before a report.

| ID  | Observation | What is known | Source |
| --- | --- | --- | --- |
| O1  | Solari on the A18 Pro (Metal) lights with the sun only: no lamp light, no bounced or sky light in shade. The same build is correct on Vulkan. | The sun's light, its shadows and sky reflections are right. What fails needs a hit's mesh and material data. Auto exposure, clouds, the atmosphere, glass, the probes, the upscaler and the material maps were each ruled out. The fault is in `bevy_solari` or wgpu's Metal backend. | `docs/solari-denoising.md`; `docs/demo.md` |
| O3  | wgpu's DX12 backend records a frame in about three times the CPU time of Vulkan: 8.0 against 2.6 ms on the RTX 3050 Ti. | Not investigated. | `docs/remaining-work.md` |
| O6  | Solari without ReSTIR and without a denoiser is too dark. | TAA rejecting the few very bright samples is a guess. | `docs/solari-denoising.md` |
| O7  | One Solari run on the Mac never finished loading. | Seen once. Not investigated. | `docs/remaining-work.md` |
| O8  | Putting `NoIndirectDrawing` on a camera that has already drawn ends the application on DX12 (RTX 4090). The next frame's mesh preprocessing raises a validation error ("`preprocess_gpu_indexed_frustum_culling_bind_group` ... is not compatible with ... `mesh preprocessing (direct)`"), which Bevy's default error handler turns into a quit. | Seen once, in a test, while looking for P18. Not tried on Vulkan. Nothing in the workspace switches it at run time. | `CHALLENGES.md` (P18) |

## Part 2. Bistro only

These came up because of the Bistro demo or its asset. Several name an engine
fact, but each mattered only for this scene.

### 10. Bevy behaviour met in the demo

#### 10.1 Shading, glass, probes and sky

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B15 | Contact shadows darken the same crevices, contacts and leaves as ambient occlusion. With both on, 1.6% of the scene's pixels were more than 20 levels darker (RTX 4090, 4K, CORTAO). | Contact shadows are off by default and have their own menu row. | Worked around | `docs/demo.md` ("Shadows and detail") |
| B18 | `ImageSamplerDescriptor::default()` is nearest on every filter. `ImagePlugin::default()` uses `ImageSamplerDescriptor::linear()`. An app that builds its own `ImagePlugin` from the descriptor's default reads every image without a sampler texel by texel, the filtered reflection maps included. | The demo's default sampler is `linear()`. | Worked around | `crates/demo/src/main.rs` (`main`) |
| B19 | Bevy uses a glTF file's sampler filters only while the default sampler is not anisotropic. | Anisotropy is opt-in (`BRT_ANISOTROPY`). | Worked around | `crates/demo/src/main.rs` (`main`) |
| B21 | Blended surfaces behind glass are not drawn: glass has written its depth by then. Every glass on the tables was empty. | The demo makes wine, beer and ice opaque. Water in a glass is still missing. | Worked around, part Open | `docs/demo.md` ("Glass and the room behind it"). Upstream: Bevy issue 8742 |
| B22 | With 0 `ScreenSpaceTransmission` steps no copy of the picture exists and every pane is black. Bevy multiplies what is seen through glass by its base colour. Bevy fades reflections out below a reflectance of 0.5. | 1 step, a glass base colour of 0.92, reflectance 0.5 with the street cubemap. | Worked around | `crates/demo/src/main.rs` (`setup`, `fix_scene_materials`) |
| B23 | Refraction needs a thickness the scene's meshes do not have. | None. | Open | `docs/demo.md` |
| B24 | Screen-space reflections need deferred rendering and do not apply to transmissive surfaces. The sky's environment map has no houses in it, so glass reflected the horizon. | The demo captures a cubemap of the street (R9). | Re-implemented | `docs/demo.md` ("What the street reflects") |
| B25 | `GeneratedEnvironmentMapLight` sizes its filtered maps from the first cubemap it is given, needs a power-of-two face, and costs time every frame while it is on the entity. | `follow_resolution` removes it and retakes the cubemap on a size change. `light_probes` keeps it for 4 frames after each cubemap. | Worked around | `crates/demo/src/street_probe.rs` |
| B26 | A sun or moon disc in the captured cubemap is too bright for the format and comes out of the filter as speckle. A few very bright texels come out as glints on every bumpy surface. | `DiscCover` hides the discs from the capture. `copy_face` holds each texel under 16. Archway, 4K, TAA, RTX 4090: mean frame-to-frame change 0.24 to 0.08. | Worked around | `crates/demo/src/street_probe.rs` |
| B50 | Bevy takes only the camera's own components off an inactive camera's render entity (`extract_cameras`). What the render systems inserted for its view stays: main and depth textures, shadow maps, the view bind group, all held after the texture cache has let them go. The street probe's capture camera is off most of the time. | `release_idle_capture_view` takes them off while it is off; they are made again when it draws. | Worked around | `crates/demo/src/street_probe.rs` |
| B27 | A `LightProbe` is a box. The bistro's room and the street are not. | Three boxes indoors and three outdoors. | Worked around | `crates/demo/src/main.rs` (`spawn_interior_probe`); `street_probe.rs` |
| B28 | Sky light has no shadows. At full strength the atmosphere's sky light washed the scene out, and it filled the closed dining room with blue light. | `AtmosphereEnvironmentMapLight` at 0.35. Solid-colour probes in the dining room. | Worked around | `crates/demo/src/main.rs` (`setup`, `spawn_interior_probe`) |
| B29 | A captured cubemap's faces must be in Bevy's order: Bevy looks cubemaps up with Z turned round. | The `FACES` table. | Worked around | `crates/demo/src/street_probe.rs` |
| B30 | The demo's clouds are not in Bevy's sky light or sky-map reflections. | None. Cloud shade is off by default. | Open | `docs/demo.md` ("Clouds") |
| B31 | Lamp emission is not scaled by the exposure. With auto exposure raising a dark picture, bloom at 0.12 laid a haze over the room. Auto exposure takes a second or two to settle. | Bloom is 0.04. | Worked around, part Open | `docs/demo.md` |
| B32 | On double-sided materials Bevy flips the normal of a face seen from behind. 100,503 of the Bistro's triangles are wound against their normals. | Rewinding at load made no measurable difference and was not kept. | Open | `docs/remaining-work.md` |
| B33 | Bevy has no tessellation stage, and its parallax mapping needs a depth map per material. | None. The asset has no height maps. | Open | `docs/remaining-work.md` |

#### 10.2 Performance and scheduling

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B9  | Bevy does not re-export `wgpu::DeviceType` or `wgpu::Backend`. | The demo compares their `Debug` names (`"IntegratedGpu"`, `"Dx12"`). | Worked around | `crates/demo/src/main.rs` (`ScaleProfile::detect`, `direct_drawing`) |
| B36 | Bevy needs the first instance of an indirect draw in the shader. On DX12 that takes a command signature that also sets root constants, and Intel's driver takes about 0.1 ms per call. Each glass mesh is a call of its own: the glass pass took 8 ms on the Iris Xe. | `NoIndirectDrawing` on Intel DX12 only. Glass pass 8.0 to 1.4 ms, 15.8 to 21.1 FPS. | Worked around | `crates/demo/src/main.rs` (`direct_drawing`); `docs/demo.md` |
| B37 | Two-phase occlusion culling costs more than it saves on the Iris Xe (15.7 against 16.0 FPS), and excludes direct drawing. | Off unless `BRT_OCCLUSION_CULLING=1`. | Worked around | `docs/perf-baseline-2026-12-05.md` (removed) |
| B38 | A scene's transforms and mesh bounds are propagated some frames after it is instanced. Meshes reach Solari's acceleration structure some frames after they are handed over. | The demo adds lamp lights 3 frames late. The AO reference waits 90 frames. | Worked around | `crates/demo/src/main.rs` (`add_pending_scene_lights`); `ao_reference.rs` |
| B39 | A new view's pipelines compile on first use. | The capture camera draws for 3 s before the first cubemap. The benchmark warms up for 12 s. | Worked around | `crates/demo/src/street_probe.rs`; `bench.rs` |
| B40 | A system takes at most 16 parameters. | Tuple and `SystemParam` groups. | Worked around | `docs/solari-denoising.md`; `crates/demo/src/settings.rs` |
| B41 | Bevy's default log filter (`wgpu=error`) hides wgpu's trace spans. | `RUST_LOG` is set for trace builds. | Worked around | `docs/demo.md` ("Benchmark mode") |

#### 10.3 Presentation and benchmark

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| B42 | `PresentMode::AutoVsync` picks `FifoRelaxed` where the driver offers it. On Vulkan a late frame is then shown at once and tears. | The demo presents with `Fifo`. `BRT_PRESENT=relaxed` is the earlier mode. | Worked around | `crates/demo/src/display.rs`; `wgpu-types` `surface.rs` |
| B43 | Vsync does not behave the same on Vulkan and DX12: Vulkan lets a late frame through, DX12 holds it. That cost the RX 6850M XT 17% of its benchmark average on DX12. | A benchmark presents without vsync. | Worked around | `crates/demo/src/bench.rs` |
| B48 | In-engine screenshots show rendered frames only, not generated ones. | `scripts/capture_screen.ps1` with `BRT_FRAMEGEN_DEBUG=only-generated`. | Open | `docs/demo.md` |

#### 10.4 Solari in the demo

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| S12 | A translucent surface is drawn forward, where the sun and lamps light it without shadows. Next to ray-lit walls the hedges glowed. | Translucency is off under Solari. | Worked around | `crates/demo/src/main.rs` (`stage_translucency`) |
| S13 | Solari is not an AO component. | The AO reference pass traces its own rays in Solari's acceleration structure and tests alpha itself. | Re-implemented | `crates/demo/src/ao_reference.rs` |
| S14 | Shade is darker than in the rasterised picture: the sky light is traced and the light probe is not used. Without a denoiser the benchmark runs at 10 FPS (RX 6850M XT), 21 (RTX 3050 Ti) and 3 (A18 Pro). | None. | Open | `docs/demo.md` |

### 11. The Bistro asset

Amazon Lumberyard Bistro in the qian-o glTF and KTX2 conversion. Changes to
the asset are stated in the Bistro pack's `ATTRIBUTION.md` (the pack is the
repository `bevy-brt-demo-bistro`; `docs/packs.md`).

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| T1  | The KTX2 textures have mip level 0 only: shimmer at a distance and wasted bandwidth. | `bistro_texprep` (removed) rewrites each as BC7 with a full mip chain. Iris Xe: about 14.5 to 16 FPS. | Worked around | `crates/bistro_texprep/src/main.rs` (removed) |
| T2  | The normal maps hold X and Y only. Blue is 0 in every texel, so every normal pointed into its surface. | `complete_normals` rebuilds blue. | Worked around | `crates/bistro_texprep/src/main.rs` (removed) |
| T3  | The normal maps are DirectX-style (green down). | `flip_normal_map_y`. | Worked around | `crates/demo/src/main.rs` (`fix_scene_materials`) |
| T4  | The Specular maps are 16x16 constants for all but three materials: one roughness (0.74) for stone, wood, cloth and chrome, and an empty occlusion channel. | `finish` sets roughness and metalness by material kind. The values are typical, not the scene's lost ones. In testing. | Worked around | `crates/demo/src/main.rs` (`finish`) |
| T5  | Several materials are marked metal with a base colour darker than any metal. They showed as dark mirrors. | `finish` makes them painted iron. | Worked around | `crates/demo/src/main.rs` (`finish`) |
| T6  | The glass has a near-black base colour. The lamp glass has a black base colour. | Clear glass at 0.92. Opal lamp glass. | Worked around | `crates/demo/src/main.rs` (`fix_scene_materials`) |
| T7  | The source glTF has emissive lamp glass and no punctual lights, and the conversion drops most lamp emission. | The demo places point lights by material name and sets the emission. | Worked around | `crates/demo/src/main.rs` (`lamp_light_for_material`, `lamp_emissive`) |
| T8  | In seven of the eight `ElectricBox` meshes the positions were turned and the normals and tangents were not. | `repairNormals` rebuilds them in `BistroExterior.bin`. | Worked around | `scripts/prepare_bistro.js` (removed) |
| T9  | The dining room's file loads 9% too small and shifted, and holds a second copy of the bistro's building. | `interior_fit` and `drop_interior_shell`. | Worked around | `crates/demo/src/main.rs` |
| T10 | The fill-light file's seven spot lights point straight up. | Off by default. | Worked around | `docs/demo.md` |
| T11 | The asset has no height or displacement maps. | None. | Open | `docs/remaining-work.md` |
| T12 | The source file contains authoring cameras. | The demo despawns them. | Worked around | `crates/demo/src/main.rs` (`fix_scene_materials`) |
| T13 | The scene is built about 1.6 times life size. | Cameras use the scene's eye height. | Worked around | `docs/demo.md` |
| B20 | The glTF loader does not read the `KHR_texture_basisu` syntax, and reads the Bistro's packed map as `KHR_materials_specular`. | `prepare_bistro.js` (removed) rewrites the glTF to core texture sources and a `metallicRoughnessTexture`. | Worked around | `scripts/prepare_bistro.js` (removed) |
| W17 | wgpu rejects BC7 textures whose width or height is not a multiple of 4. The asset has 1x1 placeholders. | `prepare_bistro.js` (removed) replaces them with small PNGs. | Worked around | `scripts/prepare_bistro.js` (removed) |
| W23 | On DX12 each rendered view costs wgpu several times what it costs on Vulkan. A point light with a shadow is six views, so the Classroom's six lamps are 36 a frame. RTX 4090, 1600x900: the night costs 8.3 ms a frame on Vulkan and 40 ms on DX12 with their shadows, 2.5 ms and 10 ms without. An RTX 3050 Ti measured 19 ms and 112 ms. Direct drawing does not help: the time is in recording and submitting the passes. | Lamp shadows are a setting (Graphics, "Lamp shadows"; `lamp_shadows` in the dev API) and start off on DX12 and on an integrated GPU. `BRT_LAMP_SHADOWS=0\|1`. | Worked around | `crates/demo/src/main.rs` (`SceneDetail::lamp_shadows`) |
| W24 | On Intel's DX12 driver 32.0.101.7095 (Iris Xe) the demo quits at start. `create_compute_pipeline` for Bevy's 'mesh preprocessing (GPU occlusion culling)' fails with a shader translation error, whichever variant compiles first. The same build runs on that GPU's Vulkan and on NVIDIA's DX12. Not yet tried: whether it predates the Classroom's shadowed lamps, and whether drawing directly avoids the pipeline. | None yet. | Open | test-machine report |
| W25 | After any stretch in which the GPU was the slower side, the demo run offscreen never got its frame rate back. Sponza, RTX 4090, Vulkan: 348 fps, 92 with its three layers on, 124 after they were off again. With the candles: 347, 20, then 17, and the Classroom itself fell from 433 to 152 fps afterwards. It looked like geometry that went on being drawn. It was not: the render phases, the per-pass GPU times and the GPU's load (40%) were all back to normal, and the missing time was CPU threads waiting inside `CommandEncoder::finish`. A window cannot start a frame until the display returns a swap chain image, so the CPU is never more than a frame or two ahead of the GPU. An offscreen image is always free, so frames were recorded faster than they were drawn and piled up behind the GPU. Each held its staging and per-frame buffers (17,000 buffers alive with the ivy on, against 2,900). wgpu-core's trackers are tables as long as the highest buffer index ever handed out. Every pass makes and frees several buffers, and the tables never shrink: after the pile-up each of the frame's 72 passes paid for the peak. DX12 did not show it only because its frames were CPU-bound from the start. | Offscreen mode gives the back pressure a swap chain gives a window. Each frame ends by waiting for a frame a few before it (`FRAMES_IN_FLIGHT`: two when this was written, four since W29) to be drawn. Sponza now: 342 fps, 149 with three layers on, 47 with the candles as well, 313 after. GPU memory no longer grows by a gigabyte when a layer is first shown. The candles are a layer of Sponza again. Found with an ETW context-switch trace (`xperf -on PROC_THREAD+LOADER+CSWITCH -stackwalk CSwitch`), after a sampling profile showed no CPU time to explain it. A game that renders to an image with no window needs the same wait. | Worked around | `crates/demo/src/offscreen.rs` (`wait_for_gpu`) |
| W26 | A scene the demo started in had no sky light; the same scene reached by a scene change had it. The Classroom from a direct start was a black room with one shaft of sun (auto exposure lifted it to something murky, which hid how wrong it was). Sponza was a sunlit patch in a dark, hazed atrium, and its exposure was blamed for it. Bevy's atmosphere probe takes its lookup textures from the first atmosphere view the query returns, once. At start-up that was the street probe's capture camera, which does not draw outside the Bistro, so the sky's cubemap was black for good. Found by diffing the dev API's state between the two ways into Sponza (everything equal but one mesh), then by captures at a fixed exposure. Those took auto exposure out of the comparison. | `bevy_pbr` patched: a probe on a view uses that view's own lookup textures and is drawn from that view only (`patches/README.md`). The dev API's state has a `lighting` section now (sun, sky light, what auto exposure measured and applied), so the next lighting fault is a number. In a window the same black sky came back by another road. It was found the first time the demo was looked at in a window after the fix. The probe borrowed its camera's lookup textures once. A window is not drawn for a few frames as it opens, and the texture cache frees what nobody asks for in three frames. The camera came back with new lookup textures while the probe read the old ones. Offscreen never misses a frame, and offscreen was all that had been checked. The probe now borrows them again whenever they change: the Classroom in a window, mean picture level 90 before, 117.8 after, offscreen 117.8. | Patched | `patches/bevy_pbr/src/atmosphere/environment.rs` |
| W27 | The clouds were gone after any scene change, in every scene, the Bistro too. The dome is the camera's child and was made once, when the cloud noise was ready; a scene change makes a new camera. | The demo keeps the dome's mesh and material, and gives a camera without a dome one. | Worked around | `crates/demo/src/clouds.rs` (`spawn_dome`) |
| W28 | GPU memory does not come all the way back when a scene is left. RTX 4090, Vulkan, offscreen, the Classroom and Sponza in turn: the Classroom at 1,452 MiB as it starts, then 1,816, 2,008 and 2,136 after each visit to Sponza. Sponza itself: 7,131, 7,393, 7,591. Each step is smaller than the last, which reads as space that is kept and partly reused, not as something leaked per visit. Bevy's mesh allocator keeps its slabs when the meshes in them are freed, and wgpu's allocator its blocks; which of the two holds this was not measured. Process memory moves little (622 to 746 MiB). | None. A person who goes through every demo in one sitting ends with more held than any one of them needs; a pack's stated need is measured from a fresh start. | Open | `crates/demo/src/scenes.rs` (`scene_swap`) |
| W29 | Offscreen measured slower than a window in one case on two GPUs, the Classroom at night with the lamps' shadows on. RTX 3050 Ti, Vulkan: 41.6 fps offscreen against 53.7 in a window. Apple A18 Pro: 15.0 against 19.9. Everywhere else offscreen is the faster by 2 to 6% on the same machines. On the A18 Pro it was the order of the runs. Measured in turn with a minute's rest between (offscreen 20.2, window 19.9, offscreen 17.1, window 18.1) the two modes cannot be told apart. The machine slows by 18% as it warms. On the 3050 Ti it is real: taken in turn the same way, offscreen 41.8 and 41.7, window 53.8 and 53.6. It is not the GPU's time. Neither mode waits for the GPU there (0.1 ms to get a swap chain image, 0.5 ms in the wait W25 added). The scene is limited by the CPU's recording and submitting of its 36 shadow views. The difference is inside the frame's `queue.submit`: 5.4 ms a frame in a window, 11.0 offscreen. The median frame is 2 ms longer offscreen (20.5 against 18.3), and the rest is stalls. The slowest frame in a hundred is 23 ms in a window and 126 ms offscreen, about eight frames of 130 to 160 ms in three hundred. The same GPU has no stalls offscreen by day (110 fps against 104 in a window) or at night without the lamps' shadows. An RTX 4090 on the same commit, in turn, vsync off: offscreen 123.3, 123.2, 123.3, window 118.1, 118.1, no stalls in either. It ran at 120 to 122 fps with one, two, three and four frames in flight. The 3050 Ti then measured the depth of the wait. None at all: 28 fps and 23 stalls. One frame: 40 fps and 11. Two: 42 and 8. Three: 49 and none in one run, ten in the next. Four: none. Windows' throttling of a process with no window made no difference, and the same machine's Iris Xe does not stall. So it is NVIDIA's laptop driver when the CPU is held close behind it, and why is not known. | Offscreen holds the CPU four frames behind the GPU, not two. `demo.measure` counts the stalls and gives each phase's longest frame, which is how this was found, and `BRT_FRAMES_IN_FLIGHT` sets the depth. A comparison of two modes on one machine is taken in turn, with rests. | Worked around | `crates/demo/src/offscreen.rs` |
| W30 | Sponza's candles lose the device on a 4 GB NVIDIA GPU and on an Iris Xe within a second or two of being switched on, with gigabytes of memory free. The error is `DeviceLost: Unknown`, then a validation error in `Device::poll`. On a 5 GB shared-memory AMD GPU they run at 5 fps. A frame of ten thousand lights that takes seconds is past what the system waits for a GPU before it resets it. | The layer is `full_only`: not offered where the pack does not run as published. The dev API still switches it on, and on such a GPU that ends the demo. | Worked around | `assets/packs/sponza/pack.toml` |
| W31 | Bevy's `DistanceFog` is on the scene's surfaces and not on the sky: a street in thick mist stood under a clear blue sky. | The weather crate draws one far sphere, the veil, with the same fog over what is behind everything: all of it along the horizon, less straight up. | Worked around | `crates/bevy_render_weather/src/rain.rs` |
| W32 | Bevy's atmosphere knows no cloud. Its sky light is a clear sky's whatever the weather, made from the sun's colour. Dim the sun for an overcast day and the sky light dims with it and stays blue. `AtmosphereEnvironmentMapLight::intensity` is read once, when the component is inserted; changing it later does nothing. | The demo gives the generated `EnvironmentMapLight` back what the weather says the sky still gives. It tints the dimmed sun towards orange so that the sky light it is turned into comes out white (`Weather::cloud_tint`). White on average only: a glossy surface that mirrors the sky overhead still mirrors it blue. Clouds in the sky light itself are not built. | Open | `crates/demo/src/main.rs` (`weather_sky_light`, `shade_sun`) |
| W33 | `DistanceFog` is one setting for a view, and it does not know a roof: with mist outside, a room was full of it. | The weather crate looks straight up from the camera with a CPU ray four times a second and thins the mist under a roof (`Shelter`). Seen from indoors, the street through the window is then in thin mist too. | Worked around | `crates/bevy_render_weather/src/lib.rs` (`find_shelter`) |
| C1  | `basis-universal` 0.3.1 passes the row pitch of uncompressed output in blocks where basisu expects pixels. basisu then writes past the buffer. | `bistro_texprep` (removed) tells the wrapper the width is 4 times larger. | Worked around | `crates/bistro_texprep/src/main.rs` (removed) |

### 12. Written for the demo

| ID  | What | Why the existing one was not used | Where |
| --- | --- | --- | --- |
| R8  | Clouds | C3. | `crates/demo/src/clouds.rs` |
| R9  | Street reflection cubemap | B24. | `crates/demo/src/street_probe.rs` |
| R12 | Lamp point lights | T7. | `crates/demo/src/main.rs` (`add_pending_scene_lights`) |

### 13. Packaging the demo

| ID  | Challenge | Handling | Status | Source |
| --- | --- | --- | --- | --- |
| K1  | In one `cargo build`, feature unification puts the demo's static DXC into the launcher (32 MB instead of 9 MB). | `xtask` runs two builds. | Worked around | `xtask/src/main.rs` |
| K3  | Bevy finds its assets through `CARGO_MANIFEST_DIR`, which for a workspace member is not the workspace root. | `configure_environment` sets it and `BEVY_ASSET_ROOT`. | Worked around | `crates/demo/src/cli.rs` |
| K5  | The package needs the Visual C++ runtime. | `copy_vc_runtime`. | Worked around | `xtask/src/main.rs` |
| K7  | Gatekeeper refuses an ad hoc signature on a downloaded copy. Notarisation has not been run. | Ad hoc signing by default, `--sign` for an identity. | Open | `docs/shipping.md` |
| K8  | `BistroExterior.bin` is 180 MB, over GitHub's 100 MB limit for a file outside LFS. | Git LFS for `.bin` and `.ktx2` while Bistro was in the repository. Bistro has left it and the largest file now is 8 MB, so LFS was dropped and source archives are complete. | Resolved | `.gitattributes` |
