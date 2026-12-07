# Copy the signed vendor runtime DLLs next to the demo executables.
#
# The SDKs themselves are never committed. They are looked for in vendor\
# (scripts\fetch_vendor_sdks.ps1 puts them there; see vendor\README.md). For an
# SDK kept elsewhere, point the environment at it or pass -FidelityFxDir /
# -XessDir:
#
#   $env:FFX_SDK  = "C:\SDKs\FidelityFX-SDK-2.4.0"
#   $env:XESS_SDK = "C:\SDKs\XeSS_SDK_3.0.2"
#   powershell -ExecutionPolicy Bypass -File scripts\stage_vendor_runtimes.ps1
#
# FSR 4 runtime: amd_fidelityfx_upscaler_dx12.dll + amd_fidelityfx_loader_dx12.dll
# XeSS runtime:  libxess.dll
# DLSS runtime:  nvngx_dlss.dll, nvngx_dlssg.dll, nvngx_dlssd.dll (from vendor\ only)

param(
    [string]$FidelityFxDir = $env:FFX_SDK,
    [string]$XessDir = $env:XESS_SDK
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Targets = @(
    (Join-Path $Root "target\release"),
    (Join-Path $Root "target\debug")
)

function Find-First([string[]]$Candidates, [string]$Name) {
    foreach ($candidate in $Candidates) {
        if ($candidate -and (Test-Path $candidate)) {
            $file = Get-ChildItem -Path $candidate -Recurse -Filter $Name -File -ErrorAction SilentlyContinue |
                Select-Object -First 1
            if ($file) { return $file.FullName }
        }
    }
    return $null
}

$Vendor = Join-Path $Root "vendor"
$ffx = Find-First @($FidelityFxDir, "$env:FFX_SDK", $Vendor) "amd_fidelityfx_upscaler_dx12.dll"
$xess = Find-First @($XessDir, "$env:XESS_SDK", $Vendor) "libxess.dll"

if (-not $ffx) {
    Write-Warning "FSR 4 runtime not found. Run scripts\fetch_vendor_sdks.ps1, or set FFX_SDK or pass -FidelityFxDir."
}
if (-not $xess) {
    Write-Warning "XeSS runtime not found. Run scripts\fetch_vendor_sdks.ps1, or set XESS_SDK or pass -XessDir."
}
# DLSS is only used by builds with the `dlss` feature, so a missing DLL is
# not worth a warning.
$dlss = @("nvngx_dlss.dll", "nvngx_dlssg.dll", "nvngx_dlssd.dll") |
    ForEach-Object { Find-First @($Vendor) $_ } | Where-Object { $_ }

foreach ($target in $Targets) {
    New-Item -ItemType Directory -Force -Path $target | Out-Null
    if ($ffx) {
        $ffxRoot = Split-Path -Parent (Split-Path -Parent $ffx)
        Copy-Item $ffx $target -Force
        $loader = Get-ChildItem -Path (Split-Path -Parent $ffx) -Filter "amd_fidelityfx_loader_dx12.dll" -File -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($loader) { Copy-Item $loader.FullName $target -Force }
    }
    if ($xess) {
        Copy-Item $xess $target -Force
    }
    foreach ($file in $dlss) {
        Copy-Item $file $target -Force
    }
}

Write-Output "Vendor runtimes staged in: $($Targets -join ', ')"
