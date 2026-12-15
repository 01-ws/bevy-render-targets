# Fire (`bevy_render_fire`)

A fire the engine makes, for a pack that has none of its own authored
(`[[fire]]`; an authored one is an `[[effect]]`, [`vfx.md`](vfx.md)). Put
`bevy_render_fire::Fire` on an entity and it burns at its origin.

## How it is made

Realistic fire in games is a flipbook made from a fluid simulation, played on a
few cards (NVIDIA's "Vulcan" demo, GPU Gems ch. 6; Houdini or EmberGen bakes).
Nothing is shipped here: `sim::bake` simulates a small 2D fire as the
application starts (a quarter of a second of one core) and keeps 64 frames as a
looping atlas.

- **The simulation** (`sim.rs`): stable fluids (Stam) with the combustion of
  Nguyen et al. 2002 on a 96 x 192 grid. Fuel comes in as four jets that drift
  and breathe at about 2 Hz, as the gaps between logs make; it burns where it is
  hot, heating the gas and leaving soot; heat rises and is lost as its fourth
  power, so the tips cool fast and tear off; vorticity confinement keeps the
  small curls. The last 16 frames fade into the first.
- **The cards** (`flame.rs`, `flame.wesl`): a large slow card in the middle and
  smaller quicker ones about it, each turning about its vertical axis to face the
  view, starting on a frame of its own, some mirrored. Frames are blended along
  their motion vectors (Guerrilla's motion-vector frame blending). The colour is
  a body's glow at 900 to 1900 K; the light rises as the sixth power of the
  temperature, so the core is far brighter than the red tips; it is drawn
  premultiplied: hot gas adds light, soot darkens what is behind. Light is in
  nits through the view's exposure.
- **Sparks and smoke**: bevy_hanabi particles; sparks stretched along their path
  and carried by a swirl, smoke alpha-blended.
- **Light**: a warm point light in the flames, flickering, with shadows for the
  larger kinds.

## Kinds

| Kind | Height | Light |
| --- | --- | --- |
| `candle` | 5 cm | 12 lm |
| `torch` | 45 cm | 700 lm |
| `brazier` | 60 cm | 1,600 lm |
| `campfire` | 85 cm | 2,600 lm |
| `bonfire` | 2.6 m | 9,000 lm |

`scale` makes any of them larger, `wind` leans the sparks and smoke, `fuel`
draws logs on a bed of coals in a ring of stones (off by default: a scene
brings its own). `demo.fire` in the dev API lights one, lists them or puts
them out.

## What it is not

No heat haze, no spreading. From almost straight above the cards read thin.
