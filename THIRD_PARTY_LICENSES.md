# Third-party notices

This repository contains code written for it (MIT, see [`LICENSE`](LICENSE)),
third-party code, and third-party assets. Each part keeps its own licence. This
file lists them, with the notice files that carry their texts.

## Overview

| What | Licence | In the repository | In a package (`cargo xtask dist`) |
| --- | --- | --- | --- |
| Code written here (the crates, shaders, scripts, documents) | MIT | yes | compiled in |
| `bevy_framegen` 0.1.1 (Nils van Lück), the base of `crates/bevy_upscalers` | MIT | yes, as modified source | compiled in |
| Bevy 0.20.1, wgpu 30 and the other Rust crates | mostly MIT OR Apache-2.0; see "Rust crates" | no (cargo fetches them); four patched copies in `patches/` | compiled in |
| The Classroom (Christophe Seux's Blender demo), the bundled scene pack | CC0 1.0 | yes, `assets/packs/classroom` | yes |
| Five materials from ambientCG, on the surfaces of the Harbour demo | CC0 1.0 | yes, at a reduced size, in `assets/packs/harbour/harbour.glb` | yes |
| Ten materials from ambientCG, the ground, bark, leaves, needles and grass of the Forest demo | CC0 1.0 | yes, at a reduced size, in `assets/packs/forest/textures` | yes |
| Prefiltered environment maps (DGriffin91/bevy_bistro_scene) | Apache-2.0 | yes, `assets/environment_maps` | yes |
| San Giuseppe Bridge HDRI (Poly Haven), prefiltered | CC0 | yes, `assets/environment_maps` | yes |
| AMD FSR SDK 2.4 (FSR 4 runtime) | AMD's SDK licence | **no** | yes, if supplied |
| Intel XeSS SDK 3.0.2 | Intel's SDK licence | **no** | yes, if supplied |
| NVIDIA DLSS SDK 310.9.16 | NVIDIA RTX SDKs licence | **no** | yes, if built with `dlss` |
| Microsoft Visual C++ runtime | Visual Studio licence terms | no | yes, on Windows |
| Apple MetalFX | part of macOS | no | no (system framework) |

No vendor SDK, header, import library or runtime DLL is part of this
repository. Their runtime files are described under "Vendor SDKs" and in
[`vendor/README.md`](vendor/README.md).

# Code

## CORTAO

CORTAO (Circular Occluder Ray-Traced Ambient Occlusion) was created by Daniel
Isheden and is distributed under the MIT licence. Reference implementation:
<https://github.com/theagentd/CORTAO>.

This workspace is an independent WGSL port and integration; it does not vendor
the reference implementation.

## Bevy

Bevy 0.20.1 and its crates are dual-licensed under MIT OR Apache-2.0.
<https://github.com/bevyengine/bevy>

Used from Bevy as it is, besides the engine: **Solari** (`bevy_solari`, the
ray-traced lighting behind the Lighting row, with its ReSTIR and world
cache), SSAO/VBAO, the atmosphere, bloom, TAA and the glTF loader. Bevy's
built-in UI font is a subset of Fira Mono (The Mozilla Foundation and
Telefonica S.A., SIL Open Font License 1.1).

## Patched copies of `wgpu-hal`, `bevy_render`, `bevy_render_macros`, `bevy_pbr`

`patches/wgpu-hal` (wgpu-hal 30.0.2), `patches/bevy_render`,
`patches/bevy_render_macros` and `patches/bevy_pbr` (Bevy 0.20.1) are copies
of the published crates with local changes, used through
`[patch.crates-io]`. All four are MIT OR Apache-2.0; each folder keeps its upstream licence files. The changes
are listed in [`patches/README.md`](patches/README.md) and marked
`bevy-render-targets patch` in the source.

wgpu: <https://github.com/gfx-rs/wgpu>

## `bevy_upscalers` and `bevy_framegen`

`crates/bevy_upscalers` is a derivative work of `bevy_framegen` 0.1.1 by Nils
van Lück (vanlueckn), published on crates.io
(<https://crates.io/crates/bevy_framegen>) under the MIT licence. It is not a
clean-room implementation: most of its source began as that crate, and the
original copyright and permission notice must travel with it. The crate was
renamed here. Its [`LICENSE`](crates/bevy_upscalers/LICENSE) keeps the original
copyright line and adds this project's.

Measured on 2026-12-08 by comparing non-comment `.rs` and `.wgsl` source lines:
99.0% of `bevy_framegen` 0.1.1's lines are present in the crate, and they make
up 73.6% of the crate's lines. The comparison is a line-multiset match after
trimming whitespace, not a diff of file history.

From `bevy_framegen`:

- the upscaling and frame-generation pipeline,
- the DLSS (NGX) binding,
- the FSR 3.1 path, including its copy of the `sp-fidelity-wgpu` backend,
- the presenter and its pacing thread,
- the tests and the example.

Added here:

- FSR 1 (`fsr1.rs`, `fsr1.wgsl`), FSR 4 (`fsr4.rs`), XeSS (`xess.rs`,
  `xess/vulkan.rs`), MetalFX (`metalfx.rs`), Ray Reconstruction
  (`ray_reconstruction.rs`), and the DX12 command lists for the native SDKs
  (`native.rs`);
- changes across `lib.rs`, `upscaling.rs`, `technique.rs`, the DLSS modules and
  the presenter.

The crate's
[`THIRD_PARTY_LICENSES.md`](crates/bevy_upscalers/THIRD_PARTY_LICENSES.md)
has the licence texts of sp-fidelity and of AMD's FidelityFX SDK.

## AMD FidelityFX FSR 3.1 and FSR 1

The FSR 3.1 WGSL path is provided by `bevy_upscalers` / `sp-fidelity`, a Rust
port of AMD's FidelityFX SDK 1.1.4. FSR 3.1 is MIT licensed. No AMD runtime DLL
is used by this path.

The FSR 1 shader (`crates/bevy_upscalers/src/fsr1.wgsl`) follows AMD's
`ffx_fsr1.h` (FidelityFX FSR 1.0, MIT, Copyright (c) 2021 Advanced Micro
Devices, Inc.).

AMD FidelityFX SDK: <https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK>

## AMD FidelityFX CACAO

The CACAO AO target in `bevy_render_targets` is an independent WGSL port of the
adaptive horizon-based ambient-occlusion technique from AMD FidelityFX CACAO.
AMD FidelityFX CACAO is distributed under the MIT licence. No AMD source files
or binaries are vendored by this repository.

AMD FidelityFX SDK: <https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK>

## Hex tiling (public algorithm)

The cells of `crates/bevy_textures` draw a texture without its repeat by the
method of:

- Eric Heitz, Fabrice Neyret, "High-Performance By-Example Noise using a
  Histogram-Preserving Blending Operator", Proceedings of the ACM on
  Computer Graphics and Interactive Techniques 1(2), 2018.
- Morten S. Mikkelsen, "Practical Real-Time Hex-Tiling", Journal of Computer
  Graphics Techniques 11(3), 2022, <https://jcgt.org/published/0011/03/05/>.

The shader was written for Bevy from the published method; its grid of
triangles is the one of Mikkelsen's reference code, which is distributed
under the MIT licence (Copyright (c) 2022 mmikk):
<https://github.com/mmikk/hextile-demo>. No file of it is vendored here.

## Space colonisation (public algorithm)

The broadleaved trees of `crates/bevy_vegetation` grow their branches by
the method of:

- Adam Runions, Brendan Lane, Przemyslaw Prusinkiewicz, "Modeling Trees with
  a Space Colonization Algorithm", Eurographics Workshop on Natural
  Phenomena, 2007.

The code was written here from the published method. No code of the
authors' is used.

## NVIDIA HBAO (public algorithm)

The HBAO AO target in `bevy_render_targets` is an independent WGSL port of
horizon-based ambient occlusion as it was published:

- Louis Bavoil, Miguel Sainz, Rouslan Dimitrov, "Image-space horizon-based
  ambient occlusion", ACM SIGGRAPH 2008 Talks,
  <https://doi.org/10.1145/1401032.1401061>.
- Louis Bavoil, Miguel Sainz, "Screen Space Ambient Occlusion", NVIDIA
  whitepaper, 2008.
- Louis Bavoil, Miguel Sainz, "Image-Space Horizon-Based Ambient Occlusion",
  in ShaderX7, 2009.

The shader was written from the algorithm. NVIDIA's reference sample
`nvpro-samples/gl_ssao` is distributed under the Apache License 2.0. No NVIDIA
source files or binaries are vendored by this repository, and NVIDIA HBAO+
(GameWorks) is not used and not included.

Reference sample: <https://github.com/nvpro-samples/gl_ssao>

A note on a patent that may concern this technique is in
[`docs/bistro.md`](docs/bistro.md), "HBAO".

## SVGF (Solari's denoiser)

The SVGF denoiser (`crates/bevy_render_targets/src/solari_svgf.rs`,
`shaders/solari_svgf.wgsl`) was written here from the published method; no
source was taken from the authors' or anyone else's implementation:

- Christoph Schied et al., "Spatiotemporal Variance-Guided Filtering:
  Real-Time Reconstruction for Path-Traced Global Illumination", High
  Performance Graphics 2017.
- Holger Dammertz et al., "Edge-Avoiding A-Trous Wavelet Transform for fast
  Global Illumination Filtering", High Performance Graphics 2010.

A note on a patent that may concern this method is in
[`docs/solari-denoising.md`](docs/solari-denoising.md).

## DirectX Shader Compiler

Windows builds of the demo link Microsoft's DirectX Shader Compiler
statically (Bevy's `statically-linked-dxc` feature, through
`mach-dxcompiler-rs`, MIT). The compiler is distributed under the University
of Illinois/NCSA Open Source License (it is built on LLVM and Clang).

<https://github.com/microsoft/DirectXShaderCompiler>

## Rust crates

The executables are built from about 620 crates, fetched by cargo and named
with their versions in `Cargo.lock`. Their licences, as the crates declare
them:

- Nearly all offer MIT, Apache-2.0, or both.
- Unicode-3.0: the ICU4X crates (`icu_*`, `zerovec`, `yoke`, `litemap` and
  their companions).
- Zlib: `foldhash`, `slotmap`, `const_panic`, `typewit`, `zlib-rs`.
- BSL-1.0: `clipboard-win`, `error-code`, `lhash`.
- ISC: `libloading`.
- BSD-3-Clause: `ogg`.
- MPL-2.0: `fsr-sdk` and `fsr-sdk-sys`, the Rust bindings to AMD's FSR SDK
  (used unmodified; their source is on crates.io).
- `epaint_default_fonts` (the launcher's fonts, through egui): Ubuntu Light
  under the Ubuntu Font Licence 1.0, Noto Emoji under the SIL Open Font
  License 1.1, Hack and emoji-icon-font under MIT.
- The Apple-only bindings `objc2`, `objc2-metal` and `objc2-metal-fx` are MIT
  or Zlib OR Apache-2.0 OR MIT.
- BSD-3-Clause: `flip-rs`, NVIDIA FLIP ported to Rust, in `xtask` only
  (`cargo xtask fidelity`); not in any package.

# Vendor SDKs (not in the repository)

## AMD FSR Upscaling 4.1.2

The native `fsr4` feature loads AMD's signed
`amd_fidelityfx_upscaler_dx12.dll` (and its loader) from AMD FSR SDK 2.4. The
SDK and runtime binaries are not in this repository. Distribution is governed
by AMD's FSR SDK licence.

AMD FSR SDK: <https://gpuopen.com/amd-fsr-sdk/>

## Intel XeSS 3.0.2

The native `xess` feature loads Intel's signed `libxess.dll` from the Intel XeSS
SDK 3.0.2. The SDK and runtime binaries are not in this repository.
Distribution is governed by Intel's XeSS SDK licence.

Intel XeSS: <https://github.com/intel/xess>

## NVIDIA DLSS

The optional `dlss` and `full` features link NVIDIA's NGX loader and use the
DLSS SDK **310.9.16**. The SDK is downloaded at build time into `target/` (or
taken from `DLSS_SDK`); it is not in this repository.

DLSS is proprietary NVIDIA technology, governed by NVIDIA's DLSS developer
licence. `cargo xtask dist` packages the runtime DLLs it finds:
`nvngx_dlss.dll`, `nvngx_dlssg.dll` for frame generation, and
`nvngx_dlssd.dll` for Ray Reconstruction (Solari's DLSS denoiser).
`scripts/fetch_vendor_sdks.ps1` fetches all three into `vendor/`; the build
itself downloads only the first two. The SDK archive, headers, import
libraries and samples are not redistributable.

NVIDIA DLSS: <https://developer.nvidia.com/rtx/dlss>

## Apple MetalFX

The MetalFX upscaler and the MetalFX denoiser call Apple's MetalFX framework,
which is part of macOS; nothing of Apple's is in the repository or in a
package. The bindings are the `objc2` crates named above.

## Microsoft Visual C++ runtime

`cargo xtask dist` places `msvcp140.dll`, `vcruntime140.dll` and
`vcruntime140_1.dll` next to the executables (app-local deployment), copied
from the `VC\Redist\MSVC\...\Microsoft.VC14x.CRT` folder of a Visual Studio
install. Microsoft lists these files as redistributable; the terms of the copy
they came from are the Visual Studio licence terms.

Visual C++ redistributable files: <https://learn.microsoft.com/cpp/windows/redistributing-visual-cpp-files>

# Assets (in the repository)

None of the assets is covered by the repository's MIT licence.
[`assets/README.md`](assets/README.md) is the index.

## Scene packs

The scenes the demo shows are packs ([`docs/packs.md`](docs/packs.md)). One is
in this repository; every other is a repository of its own and carries its own
licence and attribution files, which travel with it and are not repeated here
(the Bistro's are in `bevy-brt-demo-bistro`).

## The Classroom

"Classroom" by Christophe Seux, a Blender demo file, **CC0 1.0**, in the glTF
export of <https://github.com/ErfanMo77/gltf-research-scenes>, used as
downloaded. [`assets/packs/classroom/ATTRIBUTION.md`](assets/packs/classroom/ATTRIBUTION.md)
has the sources and the file's checksum.

## ambientCG

The Harbour demo's sand, stone, wood, rock and rust are materials created
by ambientCG (<https://ambientcg.com>, Lennart Demes), **CC0 1.0**: Ground
054, Bricks 076 C, Planks 023 A, Rock 058 and Rust 009. Their colour, normal
and roughness maps are in `assets/packs/harbour/harbour.glb` at a reduced
size; `scripts/harbour/make_harbour.py` takes them from ambientCG's own
archives, each held against its size and SHA-256.
[`assets/packs/harbour/ATTRIBUTION.md`](assets/packs/harbour/ATTRIBUTION.md)
has the links.

The Forest demo's ground, bark, leaves, needles and grass are ambientCG's
too, **CC0 1.0**: Ground 078, Ground 037, Rock 064, Ground 076, Gravel 042,
Bark 001, Bark 006, Leaf Set 024, Leaf Set 019 and Foliage 001. Their maps
are in `assets/packs/forest/textures` at a reduced size;
`scripts/forest/make_forest.py` takes them from ambientCG's own archives,
each held against its size and SHA-256.
[`assets/packs/forest/ATTRIBUTION.md`](assets/packs/forest/ATTRIBUTION.md)
has the links and what each is on.

## DGriffin91/bevy_bistro_scene

**Apache License 2.0**: <https://github.com/DGriffin91/bevy_bistro_scene>. A
copy of the licence is in
[`assets/LICENSE-APACHE-2.0.txt`](assets/LICENSE-APACHE-2.0.txt).

Files taken from it, unchanged:
`assets/environment_maps/san_giuseppe_bridge_4k_diffuse.ktx2` and
`san_giuseppe_bridge_4k_specular.ktx2`, the prefiltered environment maps.

Also used as a reference for the upstream sun transform, the bookshop camera
preset and the dielectric/alpha-clip handling of the Bistro's materials.

## San Giuseppe Bridge HDRI

San Giuseppe Bridge HDRI by Greg Zaal, Poly Haven, licensed CC0.
<https://polyhaven.com/a/san_giuseppe_bridge>

The environment maps above are prefiltered from it.
