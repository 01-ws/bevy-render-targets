# Runs one Bistro benchmark cell in a fresh process and appends one JSON line.
#
# The demo measures itself (BISTRO_BENCH_SECONDS): it waits for both glTF
# scenes and their lights, warms up, records every frame time, writes
# mean/p50/p95/p99 (and per-pass GPU times with -GpuTimings) and exits. No
# screenshot reading.
#
# Examples:
#   powershell -ExecutionPolicy Bypass -File scripts\bench_bistro.ps1 -Adapter Intel -Backend vulkan
#   powershell -ExecutionPolicy Bypass -File scripts\bench_bistro.ps1 -Adapter NVIDIA -Backend dx12 -Upscaler xess -GpuTimings
#   powershell -ExecutionPolicy Bypass -File scripts\bench_bistro.ps1 -Adapter Intel -Backend vulkan -Env @{ BISTRO_SUN_SHADOWS = "0" } -Label no-shadows

param(
    [string]$Adapter = "Intel",
    [ValidateSet("vulkan", "dx12")]
    [string]$Backend = "vulkan",
    [ValidateSet("off", "vbao", "cortao", "cacao", "hbao")]
    [string]$Ao = "off",
    [ValidateSet("off", "fsr1", "fsr31", "fsr4", "dlss", "xess")]
    [string]$Upscaler = "off",
    [ValidateSet("native", "quality", "balanced", "performance", "ultra")]
    [string]$Quality = "quality",
    [int]$Camera = 1,
    [int]$Seconds = 15,
    [int]$Warmup = 10,
    [int]$TimeoutSeconds = 300,
    [string]$Label = "",
    [string]$Out = "",
    [hashtable]$Env = @{},
    [switch]$GpuTimings,
    [switch]$Windowed,
    # Another build of the demo, e.g. target\trace\release\bistro_demo.exe (the `trace` feature).
    [string]$Exe = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
if (-not $Exe) { $Exe = Join-Path $Root "target\release\bistro_demo.exe" }
if (-not (Test-Path $Exe)) {
    throw "Missing $Exe. Build with: cargo build -p bistro_demo --release --features full"
}
if (-not $Out) {
    $Out = Join-Path (Join-Path $env:TEMP "bevy-render-targets-runs") "bench.jsonl"
}
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Out) | Out-Null
if (-not $Label) { $Label = "$Adapter-$Backend-ao_$Ao-$Upscaler-$Quality" }
$LogDir = Join-Path (Split-Path -Parent $Out) "logs"
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
$safe = ($Label -replace '[^A-Za-z0-9_.-]', '_')
$Log = Join-Path $LogDir "$safe.log"
$ErrLog = Join-Path $LogDir "$safe.err.log"

# Everything this cell sets, so it can be removed again afterwards.
$vars = @{
    WGPU_BACKEND         = $Backend
    WGPU_ADAPTER_NAME    = $Adapter
    BISTRO_AO            = $Ao
    BISTRO_UPSCALER      = $Upscaler
    BISTRO_QUALITY       = $Quality
    BISTRO_CAMERA        = "$Camera"
    BISTRO_FRAMEGEN      = "0"
    BISTRO_FULLSCREEN    = $(if ($Windowed) { "0" } else { "1" })
    BISTRO_BENCH_SECONDS = "$Seconds"
    BISTRO_BENCH_WARMUP  = "$Warmup"
    BISTRO_BENCH_OUT     = $Out
    BISTRO_BENCH_LABEL   = $Label
    RUST_LOG             = "info,wgpu_core=warn,wgpu_hal=warn,naga=warn"
}
if ($GpuTimings) { $vars["BISTRO_GPU_TIMINGS"] = "1" }
foreach ($key in $Env.Keys) { $vars[$key] = [string]$Env[$key] }

$saved = @{}
foreach ($key in $vars.Keys) {
    $saved[$key] = [Environment]::GetEnvironmentVariable($key, "Process")
    [Environment]::SetEnvironmentVariable($key, $vars[$key], "Process")
}

try {
    $process = Start-Process -FilePath $Exe -ArgumentList '--scene', 'bistro' -WorkingDirectory $Root `
        -RedirectStandardOutput $Log -RedirectStandardError $ErrLog -PassThru
    if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
        Stop-Process -Id $process.Id -Force
        Write-Warning "$Label timed out after $TimeoutSeconds s"
        $line = '{"label":"' + $Label + '","error":"timeout"}'
        Add-Content -Path $Out -Value $line
    }
} finally {
    foreach ($key in $vars.Keys) {
        [Environment]::SetEnvironmentVariable($key, $saved[$key], "Process")
    }
}

$adapterLine = Select-String -Path $ErrLog -Pattern "Renderer adapter:" -ErrorAction SilentlyContinue |
    Select-Object -First 1
if (-not $adapterLine) {
    Write-Warning "$Label : no renderer adapter line (crash before startup?); see $ErrLog"
} elseif ($Adapter -and $adapterLine.Line -notmatch [regex]::Escape($Adapter)) {
    Write-Warning "$Label : adapter mismatch, wanted '$Adapter': $($adapterLine.Line)"
}
$bench = Select-String -Path $Log -Pattern "^BENCH " -ErrorAction SilentlyContinue | Select-Object -Last 1
if ($bench) {
    $bench.Line.Substring(6)
} else {
    Write-Warning "$Label : no BENCH result; tail of $ErrLog :"
    Get-Content $ErrLog -Tail 15 -ErrorAction SilentlyContinue | ForEach-Object { Write-Warning $_ }
}
