# Build and launch the Bistro demo with the correct asset and DLSS paths.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\run_bistro.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\run_bistro.ps1 -NoBuild
#
# Extra environment variables still apply, for example:
#   $env:WGPU_BACKEND = "dx12"
#   $env:BISTRO_AO = "cortao"
#   $env:BISTRO_CAMERA = "2"

param(
    [switch]$NoBuild
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$Exe = Join-Path $Root "target\release\bistro_demo.exe"

if (-not $NoBuild) {
    Push-Location $Root
    try {
        cargo build -p bistro_demo --release
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build -p bistro_demo --release failed"
        }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path $Exe)) {
    throw "Missing $Exe. Run this script without -NoBuild first."
}

# Bevy uses CARGO_MANIFEST_DIR / BEVY_ASSET_ROOT to find the workspace assets.
# bevy_upscalers also uses CARGO_MANIFEST_DIR to find target/dlss-sdk.
$env:BEVY_ASSET_ROOT = $Root
$env:CARGO_MANIFEST_DIR = $Root

& $Exe
