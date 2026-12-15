# bevy_textures

How textures are laid over surfaces, for Bevy 0.20.

Put `Textured` on anything that has a `StandardMaterial` and name the
techniques it is laid by. Each is on its own and any may be left out:

- **Cells**: the texture without its repeat. The surface is laid with
  hexagonal cells that each shift and turn their own copy of the textures.
- **Scales**: the texture at sizes that grow with distance, so the surface
  has shapes the eye can see from anywhere and not grain of one size.
- **Wander**: brightness that drifts in patches metres across.

```rust
app.add_plugins(TexturesPlugin);
// Ground with no lines to keep: all three.
commands.spawn((Mesh3d(mesh), MeshMaterial3d(sand), Textured::default()));
// Bricks and planks have courses to keep: the wander alone.
commands.spawn((Mesh3d(wall), MeshMaterial3d(bricks), Textured::wander_only()));
```

Every map the material has is laid the same way (colour, normals, roughness
and the rest), by Bevy's own code, in the main pass and in the normal
prepass alike. A pixel is read 1, 2, 3 or 6 times, by what is asked for.

The laid material is bindless wherever Bevy draws `StandardMaterial`
bindless (a device with texture binding arrays): its textures and samplers,
the detail normal's among them, are in Bevy's binding arrays and do not
count against a shader stage's directly bound samplers, of which Apple's
GPUs have 16. On a device without binding arrays it is bound as usual, as
`StandardMaterial` is. `textured_material_is_bindless` says which, and the
plugin logs it at startup. `tests/sampler_limit.rs` draws a material with
every texture Bevy has, and a detail normal, on a device held to 16
samplers.

Measured on a sand texture that repeats every 3.5 m, seen from 30 m above:
the picture matched itself, shifted by one repeat, at 0.58 as the material
came; at 0.01 with cells.

Bevy makes no mip levels for a JPEG or a PNG. `with_mips` makes them on the
CPU, in linear light for colour; `with_mips_keeping_coverage` makes them for
a cut-out (leaves, grass) so that each level is as much leaf as the full
size, and a far crown does not thin; `stacked` makes a texture array with
its levels. `WantMips` gives an image its levels as it loads.

It builds against unpatched Bevy and needs nothing else of this repository.
