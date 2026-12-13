# Rebuilds the Bistro pack (packs\bistro) and assets\environment_maps from their upstream
# sources. The prepared pack is published as a folder of its own, so nobody has
# to run this to build or play; it is how they were made, and how to make
# them again after a change to scripts\prepare_bistro.js or
# crates\bistro_texprep. It clones two repositories (one with Git LFS), needs
# git, Git LFS, node and cargo, and the texture step takes several minutes.
#
# What it changes against upstream is written down in
# packs\bistro\ATTRIBUTION.md, a committed file: CC BY 4.0 asks for changes
# to be indicated, so keep that file in step with this script.

param(
    [string]$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path,
    [string]$Cache = (Join-Path $env:TEMP "cortao-bistro-src")
)

$ErrorActionPreference = "Stop"

if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
    throw "git is required. Install Git for Windows and Git LFS."
}
if (-not (git lfs version 2>$null)) {
    throw "Git LFS is required for the Bistro glTF bin/textures."
}

$gltfRepo = Join-Path $Cache "GLTF-Assets"
$bevyRepo = Join-Path $Cache "bevy_bistro_scene"

if (-not (Test-Path $gltfRepo)) {
    git clone --depth 1 https://github.com/qian-o/GLTF-Assets.git $gltfRepo
}
if (-not (Test-Path $bevyRepo)) {
    git clone --depth 1 https://github.com/DGriffin91/bevy_bistro_scene.git $bevyRepo
}

$src = Join-Path $gltfRepo "Bistro"
$dst = Join-Path $Root "packs\bistro"
$envDst = Join-Path $Root "assets\environment_maps"
New-Item -ItemType Directory -Force -Path $dst, $envDst | Out-Null

Copy-Item (Join-Path $src "BistroExterior.gltf") $dst -Force
Copy-Item (Join-Path $src "BistroExterior.bin") $dst -Force
Copy-Item (Join-Path $src "BistroInterior_Wine.gltf") $dst -Force
Copy-Item (Join-Path $src "BistroInterior_Wine.bin") $dst -Force
Copy-Item (Join-Path $src "LICENSE.txt") $dst -Force
# The pack has a README of its own: upstream's is kept beside it.
Copy-Item (Join-Path $src "README.md") (Join-Path $dst "README.upstream.md") -Force

robocopy (Join-Path $src "Textures") (Join-Path $dst "Textures") /E /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -gt 7) { throw "robocopy failed with exit code $LASTEXITCODE" }

# Only the maps the demo loads; the repository this comes from also has
# Bevy's pisa maps, whose source states no licence.
Copy-Item (Join-Path $bevyRepo "assets\environment_maps\san_giuseppe_bridge_4k_*.ktx2") $envDst -Force
Copy-Item (Join-Path $bevyRepo "assets\BistroExteriorFakeGI.gltf") $dst -Force

node (Join-Path $Root "scripts\prepare_bistro.js")
if ($LASTEXITCODE -ne 0) { throw "prepare_bistro.js failed" }

# The upstream KTX2 textures have no mip chain (aliasing/shimmer, flickering
# emissive dots, wasted bandwidth). Transcode them to BC7 with full mips.
# The normal maps hold X and Y only; the tool also rebuilds their blue channel.
# Idempotent: textures that already have mips are skipped.
Push-Location $Root
try {
    cargo run -p bistro_texprep --release -- (Join-Path $dst "Textures")
    if ($LASTEXITCODE -ne 0) { throw "bistro_texprep failed" }
} finally {
    Pop-Location
}

# The pack's own small files: its manifest, its title picture and its credits.
Copy-Item (Join-Path $Root "scripts\packs\bistro\*") $dst -Force

Write-Output "Bistro pack ready: $dst"
