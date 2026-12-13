# bevy_render_targets

Renderer feature selection for Bevy 0.20: ambient occlusion, temporal
upscaling, frame generation and lighting, chosen per camera and gated by what
the GPU, driver and vendor runtime can actually run.

The crate is the integration layer over `bevy_cortao`, `bevy_upscalers` and
Bevy's own renderer. It provides:

- `RenderFeatures`, the per-camera component that selects AO, upscaler,
  quality, frame generation and lighting.
- `RendererCapabilities` and the reason resources, which answer what can run
  and why something cannot.
- `RenderTargetPolicy`, which lets an application withhold a target at run
  time, from code, an environment variable or a launcher manifest.
- The ambient-only AO bridge, which lets CORTAO, CACAO and HBAO feed Bevy's
  PBR ambient path.

## Add it

```toml
[dependencies.bevy_render_targets]
path = "crates/bevy_render_targets"
features = ["full"]
```

`default` enables nothing. Features are `upscaling`, `dxc`, `fsr4`, `xess`,
`dlss` and `solari`; `full` enables all of them. `packs`, which `full` does
not enable, makes a scene of what a pack's manifest says beyond its files.
Only `dlss` links a vendor library at build time.

## Use it

```rust
use bevy::prelude::*;
use bevy_render_targets::{RenderExtrasPrePlugin, RenderExtrasPlugin, RenderFeatures};

App::new()
    .add_plugins(RenderExtrasPrePlugin)   // before DefaultPlugins
    .add_plugins(DefaultPlugins)
    .add_plugins(RenderExtrasPlugin)      // after DefaultPlugins
    .run();

commands.spawn((Camera3d::default(), RenderFeatures::default()));
```

A settings menu reads `RendererCapabilities` and the reason resources; a game
that wants to hide a target adds it to `RenderTargetPolicy`.

```rust
use bevy_render_targets::{RenderTarget, RenderTargetPolicy, UpscalerTechnique};

app.insert_resource(
    RenderTargetPolicy::default()
        .lock(UpscalerTechnique::Dlss)
        .lock(RenderTarget::FrameGeneration),
);
```

## Documentation

- [Workspace README](../../README.md) for the project and quick start.
- [Target status](../../docs/targets.md) and the
  [platform matrix](../../docs/support_matrix.md).
- [Choosing an upscaler](../../docs/upscalers.md).
- The per-technique deep dives under [`docs/`](../../docs).
