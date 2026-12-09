# Full Bistro performance matrix: GPU x backend x (AO techniques, upscalers).
#
# Two sweeps per GPU/backend, one fresh process per cell (scripts\bench_bistro.ps1):
#   - AO sweep:       upscaler Off, AO in off/vbao/cortao/cacao/hbao
#   - Upscaler sweep: AO Off, upscaler in off/fsr1/fsr31/fsr4/xess/dlss at -Quality
# Unavailable upscalers are still run: the demo no longer falls back, so the
# cell records `upscaler_unavailable` with the reason instead of a number for a
# different technique. A runtime that is not deployed on the machine is not
# that: the cell records `upscaler_failed` with `upscaler_missing_runtime`.
#
# On a machine that does not show all its GPUs at once (a laptop with a
# switchable dock, for instance), -GpuSwitch names a script of yours that is
# called with the adapter's name before that adapter's cells.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\bench_matrix.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\bench_matrix.ps1 -Adapters Intel -Backends vulkan
#   powershell -ExecutionPolicy Bypass -File scripts\bench_matrix.ps1 -GpuSwitch C:\tools\switch_gpu.ps1
#
# Output: <OutDir>\bench.jsonl plus logs\, and a Markdown summary (matrix.md).

param(
    [string[]]$Adapters = @("Intel", "NVIDIA", "AMD"),
    [string[]]$Backends = @("vulkan", "dx12"),
    [string[]]$AoTechniques = @("off", "vbao", "cortao", "cacao", "hbao"),
    [string[]]$Upscalers = @("off", "fsr1", "fsr31", "fsr4", "xess", "dlss"),
    [string]$Quality = "quality",
    [int]$Seconds = 15,
    [int]$Warmup = 10,
    [string]$OutDir = "",
    [switch]$GpuTimings,
    [string]$GpuSwitch = "",
    [hashtable]$Env = @{}
)

$ErrorActionPreference = "Stop"
# `powershell -File ... -Adapters NVIDIA,AMD` passes one string; split lists here.
$split = { param($list) @($list | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ }) }
$Adapters = & $split $Adapters
$Backends = & $split $Backends
$AoTechniques = & $split $AoTechniques
$Upscalers = & $split $Upscalers
if (-not $OutDir) {
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $OutDir = Join-Path (Join-Path $env:TEMP "bevy-render-targets-runs") "bench-$stamp"
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$Out = Join-Path $OutDir "bench.jsonl"
$bench = Join-Path $PSScriptRoot "bench_bistro.ps1"

$cells = @()
foreach ($adapter in $Adapters) {
    foreach ($backend in $Backends) {
        foreach ($ao in $AoTechniques) {
            $cells += [pscustomobject]@{ Adapter = $adapter; Backend = $backend; Ao = $ao; Upscaler = "off"; Sweep = "ao" }
        }
        foreach ($upscaler in $Upscalers) {
            if ($upscaler -eq "off") { continue } # already in the AO sweep (ao off)
            $cells += [pscustomobject]@{ Adapter = $adapter; Backend = $backend; Ao = "off"; Upscaler = $upscaler; Sweep = "upscaler" }
        }
    }
}

$switchedFor = ""
$index = 0
foreach ($cell in $cells) {
    $index++
    if ($GpuSwitch -and $cell.Adapter -ne $switchedFor) {
        Write-Host ("--- {0} {1} ---" -f $GpuSwitch, $cell.Adapter)
        & $GpuSwitch $cell.Adapter | ForEach-Object { Write-Host $_ }
        Start-Sleep -Seconds 10
        $switchedFor = $cell.Adapter
    }
    $label = "{0}-{1}-ao_{2}-{3}-{4}" -f $cell.Adapter, $cell.Backend, $cell.Ao, $cell.Upscaler, $Quality
    Write-Host ("=== [{0}/{1}] {2} ===" -f $index, $cells.Count, $label)
    try {
        $result = & $bench -Adapter $cell.Adapter -Backend $cell.Backend -Ao $cell.Ao `
            -Upscaler $cell.Upscaler -Quality $Quality -Seconds $Seconds -Warmup $Warmup `
            -Label $label -Out $Out -GpuTimings:$GpuTimings -Env $Env
        if ($result) { Write-Host $result }
    } catch {
        Write-Warning "$label failed: $_"
    }
    Start-Sleep -Seconds 2
}

# Markdown summary.
$rows = Get-Content $Out | Where-Object { $_.Trim() } | ForEach-Object { $_ | ConvertFrom-Json }
$md = @("# Bistro bench matrix", "", "Quality: $Quality, $Seconds s measured after $Warmup s warm-up, camera 1, fullscreen.", "",
    "| Cell | Adapter | Backend | AO | Upscaler | Running | FPS | mean ms | p95 ms | p99 ms | Note |",
    "| --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |")
foreach ($row in $rows) {
    $note = ""
    if ($row.upscaler_unavailable) { $note = "unavailable: " + $row.upscaler_unavailable }
    elseif ($row.upscaler_missing_runtime) { $note = "failed, runtime missing: " + $row.upscaler_failed }
    elseif ($row.upscaler_failed) { $note = "failed: " + $row.upscaler_failed }
    elseif ($row.error) { $note = $row.error }
    $md += ("| {0} | {1} | {2} | {3} | {4} | {5} | {6} | {7} | {8} | {9} | {10} |" -f `
        $row.label, $row.adapter, $row.backend, $row.ao, $row.upscaler_requested, $row.upscaler_running,
        $row.fps, $row.mean_ms, $row.p95_ms, $row.p99_ms, ($note -replace '\|', '/'))
}
$mdPath = Join-Path $OutDir "matrix.md"
$md | Set-Content -Path $mdPath -Encoding utf8
Write-Host ""
Write-Host "Results: $Out"
Write-Host "Summary: $mdPath"
