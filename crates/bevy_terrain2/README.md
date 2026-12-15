# bevy_terrain2

Ground made while the game runs, for Bevy 0.20.

Put `Terrain` on an entity and the ground is made there: rolling hills from
noise, with shapes laid over them by hand, under a material of layers that
each lie where a rule puts them. Or ground made elsewhere, brought in whole
(`Terrain::imported`): a heightmap and one weight image per layer, as an
exported Unreal landscape is.

```rust
app.add_plugins(TerrainPlugin);
commands.spawn((Camera3d::default(), TerrainViewer));
commands.spawn(Terrain {
    shape: TerrainShape { size: Vec2::splat(200.0), ..default() },
    layers: vec![
        TerrainLayer::load(&assets, "floor", "textures/floor", 2.5, LayerRule::default()),
        TerrainLayer::load(&assets, "rock", "textures/rock", 3.0, LayerRule {
            slope: [32.0, 90.0],
            ..default()
        }),
    ],
    ..default()
});
```

- **Shape.** Gradient noise in octaves, with ridges and a warp, and over it
  the shapes in a fixed order: hills and hollows, a rim of higher ground
  round the edge, a path, a flat, and a stream's course with a bed that only
  ever falls. A shape can leave a mark (`"bed"`, `"path"`, `"pond"`) that a
  layer, a growth rule or the game reads.
- **Layers.** Up to eight, each with a colour, a normal map and a data map
  (roughness, height, occlusion). Each lies by slope, by height, in patches,
  or where a shape left its mark. At every point the two strongest are read,
  laid by `bevy_textures` (no repeat, larger sizes far off), and blended by
  their own height maps: stones stand out of the moss and the moss fills
  between them.
- **Detail.** Square chunks, each at one of four levels: the coarsest whose
  cells are no larger on the screen than `TerrainDetail` allows. Skirts hide
  the seams between levels.
- **Shade.** `TerrainShade` says how much sky each place on the ground sees
  under what stands on it (a forest's crowns), and the ground's ambient and
  reflected light are less by it.
- **For the game.** `TerrainMap` holds the heights and each layer's weight;
  `TerrainGround` answers for a world point: how high, which way the ground
  faces, what lies there.

Rocks for the ground (`rocks::boulder`) are in the crate too.

A pack describes its ground with `[terrain]`, `[[terrain.layer]]` and
`[[terrain.shape]]` ([docs/packs.md](../../docs/packs.md)). How it works is in
[docs/terrain.md](../../docs/terrain.md).

It builds against unpatched Bevy and needs `bevy_textures` of this
repository.
