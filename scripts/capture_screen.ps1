# Capture the primary display with GDI.
#
# PrintWindow(PW_RENDERFULLCONTENT) can return a black image for a fullscreen
# Vulkan swapchain on some Intel drivers. This captures what the desktop is
# actually showing instead.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\capture_screen.ps1 -Out captures\screen.png

param(
    [string]$Out = "",
    [int]$Delay = 0
)

$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

Start-Sleep -Seconds $Delay

if ([string]::IsNullOrWhiteSpace($Out)) {
    $directory = Join-Path (Split-Path -Parent $PSScriptRoot) "captures"
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $Out = Join-Path $directory "screen-$stamp.png"
}

$outDirectory = Split-Path -Parent $Out
if ($outDirectory -and -not (Test-Path $outDirectory)) {
    New-Item -ItemType Directory -Force -Path $outDirectory | Out-Null
}

$bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bitmap = New-Object System.Drawing.Bitmap($bounds.Width, $bounds.Height)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)

try {
    $graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
} finally {
    $graphics.Dispose()
}

$bitmap.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bitmap.Dispose()

Write-Output "Captured primary screen ($($bounds.Width)x$($bounds.Height)) to $Out"
