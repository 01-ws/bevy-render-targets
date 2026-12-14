# bevy_hex_tiling

Textures that do not repeat, for Bevy 0.20.

Put `Untiled` on anything that has a `StandardMaterial`. The surface is laid
with hexagonal cells; each cell has its own copy of the material's textures,
shifted and turned by a chance of its own, and every pixel is the copies of
the three cells nearest it. On top of that the brightness wanders in patches
metres across. Every map the material has is read this way, by Bevy's own
code.

```rust
app.add_plugins(HexTilingPlugin);
commands.spawn((Mesh3d(mesh), MeshMaterial3d(sand), Untiled::default()));
// Bricks and planks have courses to keep: the wander alone.
commands.spawn((Mesh3d(wall), MeshMaterial3d(bricks), Untiled::wander_only()));
```

It suits sand, soil, grass, rock, rust and plaster. It costs three readings
of each texture where there was one.

It builds against unpatched Bevy and needs nothing else of this repository.
