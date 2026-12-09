# Runs the Bistro upscaler matrix one process at a time.
#
# Every cell starts a fresh bistro_demo, so the adapter, backend, upscaler and
# history state cannot leak between cells. AO is off for the control matrix;
# the scene is allowed to finish loading before the capture (-Seconds).
#
# On a machine that does not show all its GPUs at once (a laptop with a
# switchable dock, for instance), -GpuSwitch names a script of yours that is
# called with the adapter's name before that adapter's cells.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\validate_matrix.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\validate_matrix.ps1 -AdapterFilter NVIDIA
#
# Results land in %TEMP%\bevy-render-targets-runs\matrix-<timestamp>: one PNG and one log per
# cell, plus matrix.csv.

param(
    [string]$OutDir = "",
    [int]$Seconds = 45,
    [string]$AdapterFilter = "",
    [string]$GpuSwitch = "",
    [switch]$SkipNative
)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $OutDir = Join-Path (Join-Path $env:TEMP "bevy-render-targets-runs") "matrix-$stamp"
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$validate = Join-Path $PSScriptRoot "validate_bistro.ps1"

function Cell([string]$Adapter, [string]$Backend, [string]$Upscaler, [string]$Name, [string]$Quality = "quality") {
    [pscustomobject]@{
        Adapter  = $Adapter
        Backend  = $Backend
        Upscaler = $Upscaler
        Quality  = $Quality
        Name     = $Name
    }
}

$amd = @(
    Cell "AMD" "vulkan" "off"   "amd-vulkan-off"
    Cell "AMD" "vulkan" "fsr31" "amd-vulkan-fsr31"
    Cell "AMD" "vulkan" "xess"  "amd-vulkan-xess"
    Cell "AMD" "dx12"   "off"   "amd-dx12-off"
    Cell "AMD" "dx12"   "fsr31" "amd-dx12-fsr31"
    Cell "AMD" "dx12"   "fsr4"  "amd-dx12-fsr4"
    Cell "AMD" "dx12"   "xess"  "amd-dx12-xess"
)
$intel = @(
    Cell "Intel" "vulkan" "off"   "intel-vulkan-off"
    Cell "Intel" "vulkan" "fsr31" "intel-vulkan-fsr31"
    Cell "Intel" "vulkan" "xess"  "intel-vulkan-xess"
    Cell "Intel" "dx12"   "off"   "intel-dx12-off"
    Cell "Intel" "dx12"   "fsr31" "intel-dx12-fsr31"
    Cell "Intel" "dx12"   "fsr4"  "intel-dx12-fsr4"
    Cell "Intel" "dx12"   "xess"  "intel-dx12-xess"
)
$nvidia = @(
    Cell "NVIDIA" "vulkan" "off"   "nvidia-vulkan-off"
    Cell "NVIDIA" "vulkan" "fsr31" "nvidia-vulkan-fsr31"
    Cell "NVIDIA" "vulkan" "dlss"  "nvidia-vulkan-dlss"
    Cell "NVIDIA" "vulkan" "xess"  "nvidia-vulkan-xess"
    Cell "NVIDIA" "dx12"   "off"   "nvidia-dx12-off"
    Cell "NVIDIA" "dx12"   "fsr31" "nvidia-dx12-fsr31"
    Cell "NVIDIA" "dx12"   "fsr4"  "nvidia-dx12-fsr4"
    Cell "NVIDIA" "dx12"   "dlss"  "nvidia-dx12-dlss"
    Cell "NVIDIA" "dx12"   "xess"  "nvidia-dx12-xess"
)

if (-not $SkipNative) {
    $amd += @(
        Cell "AMD" "vulkan" "fsr31" "amd-vulkan-fsr31-native" "native"
        Cell "AMD" "dx12"   "fsr4"  "amd-dx12-fsr4-native"    "native"
    )
    $intel += @(
        Cell "Intel" "dx12"   "fsr31" "intel-dx12-fsr31-native"  "native"
        Cell "Intel" "vulkan" "xess"  "intel-vulkan-xess-native" "native"
    )
    $nvidia += @(
        Cell "NVIDIA" "vulkan" "dlss" "nvidia-vulkan-dlss-native" "native"
        Cell "NVIDIA" "dx12"   "dlss" "nvidia-dx12-dlss-native"   "native"
    )
}

$cells = @()
foreach ($group in @($amd, $intel, $nvidia)) {
    foreach ($cell in $group) {
        if (-not $AdapterFilter -or $cell.Adapter -eq $AdapterFilter) {
            $cells += $cell
        }
    }
}

$rows = @()
$total = $cells.Count
$index = 0
$switchedFor = ""

foreach ($cell in $cells) {
    $index++
    if ($GpuSwitch -and $cell.Adapter -ne $switchedFor) {
        Write-Host ""
        Write-Host ("--- {0} {1} ---" -f $GpuSwitch, $cell.Adapter)
        & $GpuSwitch $cell.Adapter | ForEach-Object { Write-Host $_ }
        Start-Sleep -Seconds 8
        $switchedFor = $cell.Adapter
    }

    $image = Join-Path $OutDir ("{0}.png" -f $cell.Name)
    $log = Join-Path $OutDir ("{0}.err.log" -f $cell.Name)
    Write-Host ""
    Write-Host ("=== [{0}/{1}] {2}: {3} {4} {5} ({6}) ===" -f `
        $index, $total, $cell.Name, $cell.Adapter, $cell.Backend, $cell.Upscaler, $cell.Quality)

    $lines = @()
    try {
        $lines = & $validate `
            -Adapter $cell.Adapter `
            -Backend $cell.Backend `
            -Ao off `
            -Upscaler $cell.Upscaler `
            -Quality $cell.Quality `
            -Camera 1 `
            -Seconds $Seconds `
            -Fullscreen `
            -Out $image 2>&1
        $lines | ForEach-Object { Write-Host $_ }
    } catch {
        Write-Warning ("{0} failed: {1}" -f $cell.Name, $_)
        $lines = @("ERROR: $_")
    }

    $logLines = @()
    if (Test-Path $log) {
        $logLines = Get-Content $log | Where-Object {
            $_ -match 'Renderer adapter|FSR available|FSR provider|Intel DX12|DeviceLost|suspended|ERROR|panic|upscaling failed'
        }
    }

    $rows += [pscustomobject]@{
        Cell       = $cell.Name
        Adapter    = $cell.Adapter
        Backend    = $cell.Backend
        Upscaler   = $cell.Upscaler
        Quality    = $cell.Quality
        Image      = $image
        Log        = $log
        AdapterLog = ($logLines -join " | ")
    }

    Start-Sleep -Seconds 3
}

$csv = Join-Path $OutDir "matrix.csv"
$rows | Export-Csv -NoTypeInformation -Path $csv
Write-Host ""
Write-Host "Matrix written to $csv"
$rows | Select-Object Cell, Adapter, Backend, Upscaler, Quality | Format-Table -AutoSize
