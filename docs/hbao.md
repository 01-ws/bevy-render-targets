# HBAO

HBAO is the horizon-based ambient occlusion algorithm published by Bavoil,
Sainz and Dimitrov in 2008 ("Image-space horizon-based ambient occlusion",
SIGGRAPH 2008 Talks), written in portable WGSL for this workspace. It is not
NVIDIA HBAO+: no GameWorks source or binary is involved, and HBAO+ remains a
separate, DX12-only target ([targets.md](targets.md)).

`crates/bevy_render_targets/src/hbao.rs` holds the settings component, the
extraction and preparation systems and the pass setup;
`crates/bevy_render_targets/src/shaders/hbao.wgsl` holds the four compute
entry points. The technique is selectable as `AoTechnique::Hbao`, as
`BISTRO_AO=hbao` in the demo and as the lock name `hbao`; `O` in the demo
cycles CORTAO -> VBAO -> CACAO -> HBAO -> Off.

It has run on the RX 6850M XT under Vulkan and DX12, the RTX 3050 Ti and the
Iris Xe under Vulkan, and the A18 Pro under Metal. GPU time has been measured
on the RX 6850M XT only: 0.46 ms at half resolution and 0.88 ms at full, in the
Courtyard view at 1600x900 ([Cost](#cost)).

## What it computes

For each pixel the shader takes the surface's tangent plane and walks the depth
buffer outwards along a handful of screen directions. Along one direction the
highest elevation found inside the world-space radius is the horizon; the part
of the hemisphere below that horizon is occluded, weighted by distance. Summed
over the directions and normalised, that is the pixel's occlusion:

```text
occlusion(p) = sum over directions and steps of
               max(0, sin(h_next) - sin(h)) * (1 - r^2 / R^2)
```

with `h` starting at the bias rather than at the tangent plane, `r` the
distance to the sample that raised the horizon and `R` the radius. The horizon
only ever rises, so each accepted sample contributes the sliver it newly
covers, and a distant occluder at a given elevation counts less than a near
one through the `1 - r^2/R^2` falloff.

The output is a single-channel visibility in `[0, 1]`, with no bent normal:
there is no directional term for the lighting to use, and nothing here
produces one.

## Reading the depth buffer

The only scene input is Bevy's reverse-Z depth prepass. There is no normal
prepass and no normal map: the tangent plane is rebuilt from depth, as in the
paper. The practical consequence is stated at the top of the shader, a normal
map cannot tilt the plane and make a flat wall occlude itself, and the price is
that normal-mapped relief (brick, rivets, the folds of a curtain) contributes
no occlusion of its own.

Two helpers do the work:

- `view_pos` turns a full-resolution pixel and its raw depth into a view-space
  position through the inverse projection, flipping y because Bevy's NDC is
  y-up and the texture is y-down.
- `depth_metrics` returns the view-space distance along the view axis and
  `d(raw depth)/d(distance)`, using only the depth column of the inverse
  projection. That form holds for perspective and orthographic projections,
  off-centre ones included, and `is_perspective` is decided by whether
  `clip.w_axis.w` is zero.

`world_to_pixel` converts the other way: `proj_scale / view_distance` for a
perspective camera, where `proj_scale` is `clip.y_axis.y * height * 0.5`, and a
constant for an orthographic one.

The normal comes from `reconstruct_normal`, which takes the smaller of the two
one-sided position differences along x and along y (`min_diff_pos`), crosses
them and flips the result towards the eye. At a depth edge the smaller
difference is the one that stays on the centre pixel's own surface, so the
normal does not pick up the far side of a silhouette; a neighbour with no
geometry is ignored, and a degenerate cross product falls back to the view
axis. `min_diff_depth` is the same idea for raw depth, and the blur and the
upsample use it for their slope.

## The marching loop

`hbao_ao` runs one invocation per occlusion texel in 8x8 workgroups, and skips
pixels whose depth is zero (the sky, and everything outside the picture, which
`load_depth` also reports as zero so that the screen edge neither occludes nor
is occluded).

The radius is projected first:

```text
wanted_px = radius * proj_scale / view_distance   (perspective)
wanted_px = radius * proj_scale                   (orthographic)
radius_px = min(wanted_px, 0.25 * viewport_height)
radius    = radius * radius_px / wanted_px
```

`MAX_SCREEN_RADIUS` is 0.25, the same limit CACAO has here. Clamping the screen
radius and shrinking the world radius with it keeps the falloff reaching zero
at the last step instead of ending abruptly; the cost is that close to the
camera the occlusion covers less world space than asked for. A pixel whose
radius projects under one pixel is written as unoccluded, since there is no
sample to take.

`step_px = radius_px / steps`, and the loop over directions uses
`angle = (d + noise.x) * TAU / directions`: the per-pixel value sits inside a
sector rather than rotating the whole set, so a 4x4 block of pixels covers the
directions at 128 distinct angles at High rather than 8.

`interleave` is where those values come from. A 4x4 Bayer matrix gives each
texel of a 4x4 block one value in `0..16` for the rotation; the step offset is
a second value derived from it by `(r * 7 + 3) & 15`, which is a permutation
because 7 and 16 are coprime, so both are spread evenly over the block and are
not correlated. Both are mapped to `(n + 0.5) / 16`, which keeps every phase
off the pixel grid.

Along a direction the sample distance is `max((s + noise.y) * step_px, 1.0)`,
at least a pixel out, or the sample would be the centre itself, and the sample
coordinate is `coord + round(direction * distance)`, so samples land on whole
texels. A sample is skipped when its depth is zero or when its view-space
distance exceeds the radius. Otherwise

```text
sin_elevation = dot(n, v) / length(v)
```

is the sine of its elevation above the tangent plane, and it is compared with
the running horizon, which starts at `sin_bias`. The paper measures the horizon
and the tangent from the view plane and subtracts the two sines; measuring
directly from the tangent plane is the form later implementations use and the
one taken here, with the bias as the starting horizon instead of an offset
applied afterwards.

Finally the sum is divided by `directions * (1 - sin_bias)`, so a direction
covered from the bias all the way up counts as one, and the result is clamped.
The bias enters the scale of the result only through that factor.

## Quality presets

| Preset | Directions | Steps | Depth reads per pixel |
| --- | ---: | ---: | ---: |
| Low | 4 | 4 | 16 |
| Medium | 6 | 4 | 24 |
| High (default) | 8 | 4 | 32 |
| Ultra | 8 | 8 | 64 |

The counts are before the skips for sky and out-of-radius samples, and exclude
the four reads the normal costs. High is the setting of the public reference
sample; the tables are checked to be monotonic, and High is checked to be 8 of
4, by the tests in `hbao.rs`.

## Removing the sampling pattern

The interleaved rotation is what makes 32 samples per pixel look like more, and
also what would leave a 4x4 screen-door texture if it were drawn as it stands.
Two separable passes remove it.

Each pass is a 7-tap weighted average along one axis with weights
`1 2 3 4 3 2 1`. For any offset modulo 4 the total weight is 4: taps at
`-3..=3` fall on phases `1, 2, 3, 0, 1, 2, 3`, and `1 + 3`, `2 + 2`, `3 + 1`
and `4` all come to 4. That is chosen to match the 4-texel period of
`interleave`, so on a surface, where every tap passes the depth test with the
same weight, each phase of the pattern gets the same share and the pattern
cancels exactly rather than being merely blurred.

The depth test is not a plain threshold. Raw depth is linear across the screen
on a plane under Bevy's reverse-Z projection, so the centre's neighbours give a
slope (`min_diff_depth` again, taking the side that stays on the surface) and
each tap is measured against the plane that slope predicts:

```text
off_plane = (tap_depth - (center_depth + r * slope)) * depth_per_unit / tolerance
weight    = (4 - |r|) * exp(-off_plane^2)
tolerance = 1/40 + tap_pixels / world_to_pixel(view_distance)
```

A floor seen at a shallow angle is therefore still blurred along its surface,
while a step in depth is not. The `1/40` is `BLUR_SHARPNESS` read as metres,
about 2.5 cm, and the second term is there because far away a single tap spans
more depth than that, so the tolerance has to grow with what one tap covers.
`tap_pixels` is the `scale` uniform: 1 at full resolution, 2 at half, where a
tap is two pixels wide.

The intensity exponent is applied at the end of the second pass, not to the
raw occlusion:

```text
visibility = pow(clamp(1 - occlusion, 1e-4, 1), intensity)
```

Applied to the noisy samples it would brighten their average, because
`pow` is not linear; after the blur it is a clean curve on a smooth value. The
floor of `1e-4` keeps `pow` defined when the intensity is zero.

## Resolution

At half resolution the occlusion is computed at `size / 2` in integer
arithmetic, never below one texel, one pixel in four, at the even pixel of
each 2x2 block, and the blur runs at that size too.

A fourth pass, `hbao_upsample`, rebuilds the viewport. At full resolution
`scale` is 1, `final_output` is the occlusion texture itself, and the upsample
pass does not exist.

The upsample is a depth-aware bilinear over the four corners around the pixel.
Occlusion texel `i` was computed at full-resolution pixel `2i`, so an even pixel
has a texel of its own and an odd one lies halfway between two. Each corner
gets its bilinear weight times `exp(-off_plane^2)` against the plane through
the centre pixel, with the `0.01` constant that keeps a texel usable when its
bilinear weight is zero: for an even pixel three of the four corners weigh
nothing and would otherwise drop out of the sum entirely. When no corner
belongs to this surface (a detail thinner than two pixels) the nearest texel is
taken as it is, and the sky is written as fully visible.

At half resolution the sampling cost is roughly a quarter and the two-pass blur
is seven texels wide, fourteen full-resolution pixels, which is the width
`bistro.md` quotes. It is also why the occlusion here spreads further from a
ledge or a kerb than ray-traced occlusion does: a 7-tap blur at half resolution
is a wide kernel by the standards of the other techniques in this workspace.

## How it runs in Bevy

Four entry points, one shader, one bind group layout:

| Entry point | Output | Size |
| --- | --- | --- |
| `hbao_ao` | `hbao_occlusion` | half or full |
| `hbao_blur_x` | `hbao_blurred_x` | half or full |
| `hbao_blur_y` | `hbao_occlusion` (as visibility) | half or full |
| `hbao_upsample` | `hbao_full_ao` | full, half resolution only |

The bind group is the depth view, an input `texture_2d<f32>`, a write-only
`r16float` storage texture and the uniform. Because one layout serves both
directions of the ping-pong, the first pass is given the blur target in the
slot it does not read, and the two blur passes alternate between the two
occlusion textures. All three textures come from Bevy's `TextureCache` at
`R16Float` with `STORAGE_BINDING | TEXTURE_BINDING`.

`HbaoSet` is configured in `Core3d` after `Core3dSystems::Prepass` and before
`Core3dSystems::MainPass`. Extraction skips cameras that are inactive, that are
not `Msaa::Off`, or whose `enabled` flag is false, and inserts the settings it
will use with the values clamped: radius at least 0.01, intensity at least 0,
bias in `0..=0.95`. The whole dispatch is timed as the `hbao` span through
`RenderContext::diagnostic_recorder`, which is what the benchmark's
`gpu_total_ms` sums.

The component requires `DepthPrepass` and `Msaa::Off` through `#[require]`, so
a camera cannot be given HBAO without the depth it needs. It does not require
`NormalPrepass`.

The output reaches PBR through the ambient-only bridge (`ao.rs`). HBAO's result
is already a float visibility, so unlike CORTAO's packed `R32Uint` it needs no
unpack: `prepare_hbao_ambient_bridge` swaps `final_output` straight into
`ScreenSpaceAmbientOcclusionResources::screen_space_ambient_occlusion_texture`,
and `disable_builtin_ssao` removes Bevy's `SsaoPipelineId` from bridge views so
Bevy's own SSAO dispatch does not also run. That removal has to be an exclusive
system, because `Commands` flush after `Core3d` and `prepare_ssao_pipelines`
re-adds the id every frame.

## Settings

`Hbao` is attached to the camera directly, or driven by the selector:

```rust
commands.spawn((
    Camera3d::default(),
    Transform::from_xyz(0.0, 2.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
    Hbao { radius: 0.75, ..default() },
    Msaa::Off,
));
```

| Field | Default | Meaning |
| --- | --- | --- |
| `radius` | `0.75` | World-space radius of the occlusion, in metres in the demo's scale. Its projection is clamped to a quarter of the viewport height. |
| `intensity` | `1.5` | Exponent on the visibility: 0 is no occlusion, 1 is as computed, above it is darker. The reference sample's default. |
| `bias` | `0.1` | Sine of the elevation below which nothing occludes, in `[0, 1)`. About 6 degrees. Hides the facets of coarsely tessellated curves at the cost of contact detail. |
| `quality` | `High` | Low, Medium, High or Ultra. |
| `half_resolution` | `true` | Compute one pixel in four and upsample along depth. |
| `enabled` | `true` | Keeps the settings on the camera while a higher-level selector switches technique. |

Selecting `AoTechnique::Hbao` copies `RenderFeatures::hbao_radius`,
`hbao_intensity`, `hbao_quality` and `hbao_half_resolution` onto the component
each time they differ, and leaves `bias` alone, it is the one setting the
selector does not own.

## Measured quality

Against the ray-traced reference in the Courtyard view (RX 6850M XT, Vulkan,
1600x900, 2026-12-06, CORTAO at slope 2, CACAO and HBAO at half resolution).
1.000 is the reference; below it is too dark.

| Region | No AO | CORTAO | HBAO | CACAO |
| --- | ---: | ---: | ---: | ---: |
| Hedge | 1.234 | 0.985 | 1.124 | 1.070 |
| Second hedge | 1.070 | 1.007 | 1.037 | 1.028 |
| Trees | 1.091, 1.092 | 1.007, 1.022 | 1.044, 1.042 | 1.034, 1.029 |
| Wall | 1.070 | 1.022 | 0.998 | 0.996 |
| Shop front | 1.057 | 1.019 | 1.024 | 1.018 |
| Street | 1.024 | 1.008 | 1.020 | 0.933 |
| Kerb | 1.073 | 1.027 | 1.011 | 0.944 |
| Sum of the differences, 9 regions | 0.72 | 0.13 | 0.31 | 0.31 |

- On the wall and the kerb it is the closest of the three to the traced result
  (0.2% and 1.1%), and on the hedge it is the furthest off: 12% too light. The
  walk measures how far the leaves rise above the plane through the pixel, and
  on a leaf card that plane says little about how much of the hemisphere the
  pixel sees; the wide half-resolution blur then spreads what occlusion there
  is further still.
- It is softer than CORTAO and CACAO throughout: occlusion reaches further from
  a ledge, a kerb or a doorway, which reads as a broad grey rather than a line
  of contact shadow.
- Its total over the nine regions matches CACAO's (0.31 each) with the
  difference in the other direction: CACAO is too dark on the street and the
  kerb, HBAO too light on the hedge.

The demo runs it at the component defaults, radius 0.75, intensity 1.5, High
quality, half resolution, the same radius and resolution CORTAO uses there.

## Cost

Same view at 1600x900, one run per cell:

| Technique | Resolution | GPU time |
| --- | --- | ---: |
| HBAO | half | 0.46 ms |
| HBAO | full | 0.88 ms |
| CACAO | half | 0.68 ms |
| CORTAO | half | 0.38 ms |

Full resolution costs 1.9 times half, which is roughly the expected shape:
four times the pixels to march and a blur over four times as many texels, less
the upsample pass that half resolution adds.

Within the noise of a single run the frame rate against CORTAO is unchanged:
89.1 FPS against 89.0 on the RX 6850M XT under DX12, 55.5 against 55.7 on the
RTX 3050 Ti under Vulkan, 22.2 against 21.8 on Iris Xe under Vulkan, and 20.1
against 19.8 on the A18 Pro in a still view
([perf-baseline-2026-12-05.md](perf-baseline-2026-12-05.md)). The GPU times
above are the measurement; the frame rates are a whole-frame comparison and
cannot resolve a pass under a millisecond.

## Where it differs from the paper

- The horizon and the elevation are measured from the tangent plane, with the
  bias as the starting horizon, instead of measuring both from the view plane
  and subtracting the sines.
- The accumulated sum is normalised by `directions * (1 - sin_bias)` rather
  than by the paper's normalisation, and clamped to `[0, 1]`.
- The directions and steps are interleaved on a 4x4 Bayer pattern, and that
  pattern is then removed by a blur whose weights are matched to its period.
- The blur is a separable 7-tap plane-predicted average in two passes, and the
  intensity exponent is applied after it rather than to the raw samples.
- The screen radius is clamped to a quarter of the picture's height and the
  world radius shrinks with it, so a pixel close to the camera occludes less
  world space than its radius asks for.
- The output is `R16Float` visibility, for the ambient-only bridge. There are
  no bent normals and no occlusion-plus-direction packing.

Defaults borrowed from the public reference sample (`nvpro-samples/gl_ssao`,
Apache-2.0, per [targets.md](targets.md)): High as 8 directions of 4 steps,
intensity 1.5, and the 1/40 blur sharpness read as metres.

## Limits

- **Scalar output.** Without bent normals the result cannot drive specular
  occlusion or a directional ambient term; it multiplies ambient light and
  nothing else.
- **No normal maps.** The plane comes from depth, so relief that exists only in
  a normal map is invisible to it. This cuts both ways and is deliberate: a
  wall with a normal map does not occlude itself.
- **Wide kernel.** The half-resolution blur is about 14 full-resolution pixels,
  so contact detail on thin geometry is spread and the occlusion reads softer
  than the traced reference.
- **Static pattern.** The interleave depends only on screen position, so there
  is no per-frame rotation and no temporal noise to resolve, HBAO needs no TAA
  to look still, unlike CORTAO, but the blur is the only thing removing the
  4x4 pattern, and on geometry with detail at that frequency a faint texture
  can survive it.
- **Sub-pixel radii.** A pixel whose radius projects under one pixel is written
  as unoccluded, so distant geometry under a small radius loses its occlusion
  entirely rather than fading out.
- **MSAA.** Must be off, as for every technique on this bridge; extraction
  drops cameras that are not.

## Patent note

NVIDIA holds US 8,878,849 B2, "Horizon split ambient occlusion" (filed 2007,
granted 2014, listed as active). Whether it covers this algorithm is a legal
question that the project has not examined; it is flagged for the project owner
in [bistro.md](bistro.md) and [remaining-work.md](remaining-work.md). This
document records the patent's existence and nothing more.

## References

- Bavoil, Sainz and Dimitrov, "Image-space horizon-based ambient occlusion",
  SIGGRAPH 2008 Talks: the algorithm, and the bias, horizon and
  distance-attenuation terms this implementation follows.
- `nvpro-samples/gl_ssao` (Apache-2.0), the public reference sample, for the
  defaults named above.
- [bistro.md](bistro.md), "HBAO": the demo's panel rows and the patent note.
- [cortao.md](cortao.md), "Measured against ray-traced occlusion": the other
  techniques against the same reference.
- [support_matrix.md](support_matrix.md), [targets.md](targets.md) and
  [perf-baseline-2026-12-05.md](perf-baseline-2026-12-05.md): status, selection
  names and benchmark rows.
