# Authored effects (`bevy_render_vfx`)

A scene's effects are what its artist made them: the Beach House's campfire is
Unreal's Starter Content `P_Fire` as the level places it, at half scale, on the fire
pit. They are not remade by hand for each engine. Each effect is described once,
engine-neutrally, in an `*.effect.json`; every engine plays the same file with its
own particles. `bevy_render_vfx` is Bevy's player (bevy_hanabi).

```
<System>.effect.json + its textures       (made by a converter, or by hand)
pack.toml [[effect]] file = "fx/P_Fire/P_Fire.effect.json", position = [...]
Bevy: bevy_render_vfx::AuthoredEffect ── Hanabi effects, one per emitter
```

## The file (format 1)

Metres and seconds, glTF's axes (+Y up), about the effect's origin, with the
authoring tool's rotation and scale already applied: an engine places it at a
position and turns it no further.

| Key | What |
| --- | --- |
| `format`, `name`, `source` | 1; the system's name; where it came from |
| `emitters[]` | One per emitter, in the authored order |
| `texture` | A file beside the effect file; none is a soft round dot (Unreal's radial gradient to the fourth power) |
| `opacity_from` | `red` or `alpha`: the texture channel that is the opacity |
| `lit` | Lit by the scene where it was made (smoke) |
| `blend` | `alpha` or `add` |
| `orient` | `camera` (faces the view) or `velocity` (drawn along its path: its height runs along the path) |
| `grid`, `frames` | The flipbook's columns and rows; its first and last frame, played over the particle's life |
| `rate`, `lifetime` | Particles a second; seconds, least and most |
| `shape` | `point`; `sphere` (`centre`, `radius`, `surface`); `box` (`min`, `max`) |
| `outward` | Velocity away from the shape's centre per metre of offset (1/s), least and most |
| `velocity`, `acceleration` | Start velocity (least and most); constant acceleration |
| `size`, `size_over_life` | Width and height, least and most; multipliers `[t, w, h]` over life |
| `color_over_life`, `alpha_over_life` | `[t, r, g, b]` HDR, as authored; `[t, a]`, at most 1 |
| `rotation` | `random` or `none` |
| `orbit` | `radius`, `turns_per_second` |
| `speed_stretch` | `per_metre_per_second`, `max`: drawn longer the faster it moves |
| `floor` | What falls below this height about the origin is gone |
| `light` | The particles give light: `brightness`, `color_scale`, `radius_scale` (the authoring tool's) |
| `unsupported` | What the source had that the format has no word for |

## Where the files come from

The file is the contract: any tool that writes it can bring effects in. Converters
from other engines (Unreal's Cascade, for one) are tools of their own, outside this
repository. Niagara systems have no converter yet.

## Playing it in Bevy

| Effect file | Hanabi |
| --- | --- |
| Colour | Baked into the colour gradient at the view's exposure (`NITS_PER_UNIT` nits for a colour of 1, 250, matched by eye to Unreal's fire); made again when the exposure moves half a stop, at most once in three seconds, which starts the particles over |
| `lit` | Drawn at `LIT_SHARE` (1.2) of its colour: smoke near a fire is lit by the fire's particle lights |
| Flipbook | `FlipbookModifier`, frames over life, no blending between frames |
| `velocity` orientation | `AlongVelocity`, with width and height swapped (Hanabi runs X along the path) |
| Particle lights | One flickering point light at the effect: brightness × particles alive × 100 lumens |
| Orbit | A swirl about the effect's axis |
| Simulation | In the effect's own space (effects stand still; an orbit and a floor are about the origin) |
| Texture slots | One named for each emitter: Hanabi drew one effect's sprites with another's texture when their slots had the same name |

`BRT_VFX_NITS` replaces the calibration for matching a new effect by eye.

## What it is not

- The heat distortion (refraction) is not drawn, and sparks do not bounce off the
  ground; they stop at it.
- Bevy's tone mapper (TonyMcMapface) rolls very bright saturated colours to white
  where Unreal's ACES keeps them yellow-orange: the fire is paler than Unreal's at the
  same light. Accepted for now (2026-12-14).
- Unreal's dusk at the Beach House is far darker than this demo's sun at the same
  height, so the fire's light does not take over the sand as it does there.
