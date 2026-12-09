# Capture the visible contents of a window with PrintWindow(PW_RENDERFULLCONTENT).
#
# This is the validation capture path used for the Bistro scene: it reads the
# window's swapchain content directly, so it also works on a local display and
# does not need a desktop screenshot. Do not use this for frame-time numbers.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\capture_window.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\capture_window.ps1 -ProcessName bistro_demo -Out captures\bookshop_cacao.png
#   powershell -ExecutionPolicy Bypass -File scripts\capture_window.ps1 -Delay 10
#
# The process must already be running. Output defaults to captures\<process>-<timestamp>.png.

param(
    [string]$ProcessName = "bistro_demo",
    [string]$Out = "",
    [int]$Delay = 3
)

$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;

public static class BistroWindowCapture
{
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT
    {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);

    [DllImport("user32.dll")]
    public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint flags);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
}
"@

Start-Sleep -Seconds $Delay

$process = Get-Process -Name $ProcessName -ErrorAction Stop |
    Where-Object { $_.MainWindowHandle -ne 0 } |
    Select-Object -First 1

if (-not $process) {
    throw "No visible window found for process '$ProcessName'."
}

$handle = $process.MainWindowHandle

# An occluded Vulkan swapchain may stop presenting; bring the window forward
# before PrintWindow reads it.
[BistroWindowCapture]::ShowWindow($handle, 9) | Out-Null
[BistroWindowCapture]::SetForegroundWindow($handle) | Out-Null
Start-Sleep -Milliseconds 750

$rect = New-Object BistroWindowCapture+RECT
if (-not [BistroWindowCapture]::GetWindowRect($handle, [ref]$rect)) {
    throw "GetWindowRect failed for '$ProcessName'."
}

$width = $rect.Right - $rect.Left
$height = $rect.Bottom - $rect.Top
if ($width -le 0 -or $height -le 0) {
    throw "Window '$ProcessName' has an invalid size (${width}x${height})."
}

$bitmap = New-Object System.Drawing.Bitmap($width, $height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$hdc = $graphics.GetHdc()

try {
    # PW_RENDERFULLCONTENT = 2. This asks DWM for the composed window content,
    # which is what a GPU-accelerated swapchain needs.
    if (-not [BistroWindowCapture]::PrintWindow($handle, $hdc, 2)) {
        throw "PrintWindow failed for '$ProcessName'."
    }
} finally {
    $graphics.ReleaseHdc($hdc)
    $graphics.Dispose()
}

if ([string]::IsNullOrWhiteSpace($Out)) {
    $directory = Join-Path (Split-Path -Parent $PSScriptRoot) "captures"
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $Out = Join-Path $directory "$ProcessName-$stamp.png"
}

$outDirectory = Split-Path -Parent $Out
if ($outDirectory -and -not (Test-Path $outDirectory)) {
    New-Item -ItemType Directory -Force -Path $outDirectory | Out-Null
}

$bitmap.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bitmap.Dispose()

Write-Output "Captured $ProcessName window (${width}x${height}) to $Out"
