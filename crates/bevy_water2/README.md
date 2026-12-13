# bevy_water2

Water for Bevy 0.20.

- A sheet that lies level, or carries a swell that moves its surface.
- `WaterLevel` tells a game the height of the water anywhere; `Floats` sets
  a thing on it and leans it with the waves.
- A shore: the waves ease where the water is shallow, and foam washes the
  beach. An endless sheet goes on to the horizon.
- Foam as lace: on crests, at edges, on a current, behind a boat.
- `Stirs` and `Splash`: rings and wakes from what moves in the water.
- `Fills` and `Spring`: water that runs over the ground, pools, spills and
  drains.
- Ripples and flow, the bed seen through the real depth of water, rain,
  bright lines on a shallow bed, a planar reflection of the scene, and the
  view from under the surface.

```rust
app.add_plugins(WaterPlugin);
commands.spawn((Camera3d::default(), DepthPrepass, WaterViewer));
commands.spawn((
    Water {
        size: Vec2::new(400.0, 340.0),
        swell: 0.7,
        shore: true,
        endless: true,
        ..default()
    },
    Transform::from_xyz(0.0, 0.0, 0.0),
));
commands.spawn((Floats::default(), Stirs::default(), Transform::default()));
```

What each part does, how, and what it does not do yet:
[docs/water.md](../../docs/water.md).

It builds against unpatched Bevy and needs nothing else of this repository.
