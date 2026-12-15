# Launch one validation configuration (a pack, -Scene; the Proving Ground by default), capture a window image, and stop.
#
# Examples:
#   powershell -ExecutionPolicy Bypass -File scripts\validate.ps1 -Adapter AMD -Backend dx12 -Ao cacao -Upscaler fsr4
#   powershell -ExecutionPolicy Bypass -File scripts\validate.ps1 -Adapter Intel -Backend dx12 -Ao cacao -Upscaler xess
#   powershell -ExecutionPolicy Bypass -File scripts\validate.ps1 -Adapter NVIDIA -Backend vulkan -Ao cacao -Upscaler dlss -Features full
#
# The adapter name is matched case-insensitively by Bevy. Use `-Adapter ""` to
# let wgpu choose. The process is stopped after -Seconds.

param(
    [string]$Scene = "proving-ground",
    [string]$Adapter = "AMD",
    [ValidateSet("vulkan", "dx12")]
    [string]$Backend = "dx12",
    [ValidateSet("off", "vbao", "cortao", "cacao", "hbao")]
    [string]$Ao = "cacao",
    [ValidateSet("off", "fsr1", "fsr31", "fsr4", "dlss", "xess")]
    [string]$Upscaler = "off",
    [ValidateSet("native", "quality", "balanced", "performance", "ultra")]
    [string]$Quality = "quality",
    [int]$Camera = 1,
    [int]$Seconds = 40,
    [switch]$Fullscreen,
    [switch]$Desktop,
    [string]$Out = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Exe = Join-Path $Root "target\release\demo.exe"
if (-not (Test-Path $Exe)) {
    throw "Missing $Exe. Build with: cargo build -p demo --release --features full"
}

if (-not $Out) {
    $runs = Join-Path $env:TEMP "bevy-render-targets-runs"
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $Out = Join-Path $runs "$Adapter-$Backend-$Ao-$Upscaler-$stamp.png"
}
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Out) | Out-Null
$Log = [System.IO.Path]::ChangeExtension($Out, ".log")
$ErrLog = [System.IO.Path]::ChangeExtension($Out, ".err.log")

$env:WGPU_BACKEND = $Backend
if ($Adapter) { $env:WGPU_ADAPTER_NAME = $Adapter }
$env:BRT_AO = $Ao
$env:BRT_UPSCALER = $Upscaler
$env:BRT_QUALITY = $Quality
$env:BRT_CAMERA = "$Camera"
$env:BRT_FULLSCREEN = if ($Fullscreen) { "1" } else { "0" }
$env:RUST_LOG = "info,wgpu_core=warn,naga=warn"

$process = Start-Process -FilePath $Exe -ArgumentList '--scene', $Scene -RedirectStandardOutput $Log -RedirectStandardError $ErrLog -PassThru
Start-Sleep -Seconds $Seconds

if (-not $process.HasExited) {
    if ($Desktop) {
        & (Join-Path $PSScriptRoot "capture_screen.ps1") -Out $Out -Delay 0 | Out-Null
    } else {
        & (Join-Path $PSScriptRoot "capture_window.ps1") -ProcessName demo -Out $Out -Delay 0 | Out-Null
    }
    Stop-Process -Id $process.Id -Force
} else {
    Write-Warning "demo exited before capture (exit $($process.ExitCode))"
}

Write-Output "Image: $Out"
Write-Output "Log:   $ErrLog"
Select-String -Path $ErrLog -Pattern "AdapterInfo|Renderer adapter|available|unavailable|ERROR|DeviceLost|panic|upscaling failed" -CaseSensitive:$false |
    ForEach-Object { $_.Line } |
    Select-Object -Last 20

if ($Adapter) {
    $actual = Select-String -Path $ErrLog -Pattern "Renderer adapter:\s*(.+?)\s*\(" |
        Select-Object -First 1
    if (-not $actual) {
        Write-Warning "No renderer adapter line; could not verify requested adapter '$Adapter'."
    } elseif ($actual.Line -notmatch [regex]::Escape($Adapter)) {
        throw "Adapter mismatch: requested '$Adapter', got '$($actual.Line.Trim())'. The adapter was not enumerated; check that this GPU is enabled and that the name matches."
    }
}
