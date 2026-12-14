# bevy_vegetation

Trees and grass grown while the game runs, for Bevy 0.20.

A `Species` is a kind of plant: its form, its size and the textures of its
bark and its leaves. Once the textures have loaded it is grown: a few
variants, each with its meshes at four levels of detail and the materials
they are drawn with.

```rust
app.add_plugins(VegetationPlugin);
commands.spawn(Species {
    shape: Shape { form: Form::Conifer, height: 22.0, ..default() },
    bark: Some(SpeciesTextures::load(&assets, "textures/spruce_bark", false)),
    foliage: SpeciesTextures::load(&assets, "textures/needles", true),
    ..default()
});
```

- **Broadleaved trees** are grown by space colonisation: points are
  scattered through the crown and the branches grow towards them, step by
  step, until the crown is full. A branch is as thick as the branches it
  carries need it to be.
- **Conifers** grow in whorls: a straight trunk, a ring of branches every
  so often, shorter towards the top, each with sprigs of needles.
- **Grass** is tufts of curved blades.
- **Leaves from an atlas.** Each opaque island of a leaf texture is a card;
  twigs are drawn from single leaves on the CPU, so one photograph of a few
  leaves makes the twigs a tree carries.
- **Detail.** Four levels. A coarser level has fewer sides to a branch,
  leaves out the thinner ones, and keeps fewer leaves, each drawn larger, so
  the crown covers what it did.
- **Wind.** Every vertex carries how much it sways, where in its sway it
  is, and how much it flutters. The trunk barely moves, thin branches more,
  leaf tips most, in the main pass and in the prepass alike, so shadows and
  motion vectors move with the plant. `Wind` sets the velocity, the gusts,
  the bend and the flutter.

Placing them is `bevy_render_scatter`'s: a species' variants and levels are
what it draws. A pack describes its plants with `[[species]]` and where they
grow with `[[growth]]` ([docs/packs.md](../../docs/packs.md)). How it works
is in [docs/vegetation.md](../../docs/vegetation.md).

It builds against unpatched Bevy and needs `bevy_textures` of this
repository, for the textures' mip levels.
