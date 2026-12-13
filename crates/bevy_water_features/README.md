# bevy_water_features

Water for Bevy 0.20: a level surface that ripples and flows, shows what is
under it by the real depth of water, foams where it meets something, takes
rain, and mirrors the scene with a planar reflection.

```rust
app.add_plugins(WaterPlugin);
commands.spawn((Camera3d::default(), DepthPrepass, WaterViewer));
commands.spawn((
    Water { size: Vec2::new(40.0, 25.0), flow: Vec2::new(0.6, 0.0), ..default() },
    Transform::from_xyz(0.0, 0.4, 0.0),
));
```

What each part does, how, and what it does not do yet:
[docs/water.md](../../docs/water.md).

It builds against unpatched Bevy and needs nothing else of this repository.
