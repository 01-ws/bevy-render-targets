# Bistro: attribution and changes

## The work

> Amazon Lumberyard Bistro, Open Research Content Archive (ORCA).
> Amazon Lumberyard, 2017.
> <https://developer.nvidia.com/orca/amazon-lumberyard-bistro>

Licensed under the Creative Commons Attribution 4.0 International licence
(CC BY 4.0): <https://creativecommons.org/licenses/by/4.0/>. The full text is
in [`LICENSE.txt`](LICENSE.txt). The licence comes with a disclaimer of
warranties, which applies to these files as well.

```bibtex
@misc{ORCAAmazonBistro,
  title = {Amazon Lumberyard Bistro, Open Research Content Archive (ORCA)},
  author = {Amazon Lumberyard},
  year = {2017},
  month = {July},
  note = {\small \texttt{http://developer.nvidia.com/orca/amazon-lumberyard-bistro}},
  url = {http://developer.nvidia.com/orca/amazon-lumberyard-bistro}
}
```

The files in this folder are **not the original**. They are an adaptation,
made in two steps, and are passed on under the same licence, CC BY 4.0.

## Changes made before us

The glTF 2.0 + KTX2 conversion by qian-o
(<https://github.com/qian-o/GLTF-Assets>, folder `Bistro`), itself CC BY 4.0.
Its own description is in [`README.upstream.md`](README.upstream.md), kept as it came:

- scenes converted from FBX (ORCA version 5.2) to glTF 2.0 (`.gltf` + `.bin`),
- textures converted from DDS to KTX2 (UASTC, one level each).

Of its three scenes this folder has `BistroExterior` and
`BistroInterior_Wine`; `BistroInterior` and the HDR environment map were left
out (the engine brings its own environment maps), and so were 66 texture
files that neither of the two scenes refers to.

## Changes made in this project

To the two `.gltf` files, by `scripts/prepare_bistro.js`:

- the `KHR_texture_basisu` extension syntax was removed (each texture names
  its KTX2 image as its core `source`);
- the packed Specular texture (R occlusion, G roughness, B metalness) was
  moved from `KHR_materials_specular` to
  `pbrMetallicRoughness.metallicRoughnessTexture`, with both factors set to
  1, and the `KHR_materials_specular` blocks were removed;
- images smaller than 4x4 texels were replaced by `Textures/FlatNormal.png`
  or `Textures/FlatWhite.png`, two 1x1 images made here;
- `asset.copyright` was set to the attribution line.

To the textures in `Textures/`, by `crates/bistro_texprep`:

- every single-level UASTC texture was rewritten as BC7 with a full mip
  chain (level 0 transcoded, level 1 box-filtered in linear light, the
  smaller levels encoded by Basis Universal);
- the normal maps, which held X and Y only, had their blue channel rebuilt
  as `sqrt(1 - x^2 - y^2)`, so their level 0 was encoded again.

To `BistroExterior.bin` (geometry), by the same script: in seven of the
eight `ElectricBox` meshes the normals and tangents did not follow their
surfaces (the positions had been turned and the normals had not, so most
lay at about 90 degrees to the surface). They were rebuilt from each mesh's
triangles and UVs, the way the eighth, correct copy is built; the script
checks that the rebuild reproduces that copy before it writes anything.
Positions, UVs and indices are unchanged, and so is
`BistroInterior_Wine.bin`.

What the demo changes when it loads the scene (materials read as glass or
foliage, the dining room placed in the building, lights) is code in
`crates/bistro_demo` and changes no file here.

To get the unchanged conversion and repeat these steps, run
`scripts/fetch_bistro.ps1`.

## Not part of the Bistro

`BistroExteriorFakeGI.gltf` is a rig of fill lights from
DGriffin91/bevy_bistro_scene
(<https://github.com/DGriffin91/bevy_bistro_scene>), Apache License 2.0,
unchanged; a copy of that licence is in
[`../LICENSE-APACHE-2.0.txt`](../LICENSE-APACHE-2.0.txt). It contains no
geometry or textures of the Bistro.
