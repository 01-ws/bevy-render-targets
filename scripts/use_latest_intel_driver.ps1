# Binds the Intel Iris Xe to the newest Intel display driver already in the
# Windows driver store.
#
# Why this is needed: Intel's installer adds its generic driver, which matches
# the GPU only by its device id (PCI\VEN_8086&DEV_46A6). The laptop maker's
# driver matches the full hardware id (with SUBSYS), so Windows ranks it
# higher even when it is years older, and Windows Update reinstalls it within a
# minute or two of Intel's installer finishing. XeSS then refuses to run with
# XESS_RESULT_ERROR_UNSUPPORTED_DRIVER.
#
# Run from an elevated PowerShell. The screen goes black for a few seconds
# while the driver restarts. Without -RemoveOlder nothing is deleted: the
# older driver stays in the store, and Device Manager > Roll Back Driver
# undoes this.
#
# Evidence (setupapi.dev.log, 2026-12-04): both reinstalls of 31.0.101.3962
# were "Install Windows Update driver" sections run by wuaucltcore.exe from
# SoftwareDistribution\Download. Optimus and XG Mobile switching do not choose
# drivers, but any later reinstall of the device (PnP, a hardware change,
# Windows Update) picks the best-ranked package in the store, which is the
# OEM one while it is there. `pnputil /enum-devices /instanceid <id> /drivers`
# shows the ranking.
#
# -RemoveOlder deletes the older Intel base driver packages (iigd_dch.inf)
# for this GPU from the driver store once the newest is bound, so nothing
# outranks it. Roll Back Driver then has nothing to go back to; the OEM
# driver can be reinstalled from the laptop maker's support page.
#
#   powershell -ExecutionPolicy Bypass -File scripts\use_latest_intel_driver.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\use_latest_intel_driver.ps1 -WhatIf
#   powershell -ExecutionPolicy Bypass -File scripts\use_latest_intel_driver.ps1 -RemoveOlder -WhatIf
#   powershell -ExecutionPolicy Bypass -File scripts\use_latest_intel_driver.ps1 -RemoveOlder

param([switch]$WhatIf, [switch]$RemoveOlder)

$ErrorActionPreference = "Stop"

$device = Get-PnpDevice -Class Display | Where-Object { $_.InstanceId -like 'PCI\VEN_8086*' } | Select-Object -First 1
if (-not $device) { throw "No Intel display adapter found." }
$current = (Get-CimInstance Win32_VideoController | Where-Object { $_.PNPDeviceID -eq $device.InstanceId }).DriverVersion
$deviceId = ($device.InstanceId -split '&SUBSYS')[0]   # PCI\VEN_8086&DEV_xxxx

# Newest Intel iigd_dch package in the store that lists this device id.
$newest = Get-ChildItem "$env:SystemRoot\System32\DriverStore\FileRepository" -Directory -Filter "iigd_dch.inf_amd64_*" |
    ForEach-Object {
        $inf = Join-Path $_.FullName "iigd_dch.inf"
        if (-not (Test-Path $inf)) { return }
        if (-not (Select-String -Path $inf -SimpleMatch "$deviceId" -Quiet)) { return }
        $line = (Select-String -Path $inf -Pattern '^\s*DriverVer' | Select-Object -First 1).Line
        [pscustomobject]@{ Inf = $inf; Version = [version](($line -split ',')[-1].Trim()) }
    } | Sort-Object Version -Descending | Select-Object -First 1
if (-not $newest) { throw "No Intel driver package in the store lists $deviceId. Run Intel's installer first." }

function Remove-OlderIntelPackages([version]$keep) {
    # Published names (oemNN.inf) of iigd_dch.inf packages older than $keep
    # that list this device id.
    $blocks = (pnputil /enum-drivers /class Display | Out-String) -split "(\r?\n){2,}"
    foreach ($b in $blocks) {
        if ($b -notmatch 'Original Name:\s+iigd_dch\.inf') { continue }
        $oem = [regex]::Match($b, 'Published Name:\s+(oem\d+\.inf)').Groups[1].Value
        $ver = [version][regex]::Match($b, 'Driver Version:\s+\S+\s+([\d.]+)').Groups[1].Value
        if (-not $oem -or $ver -ge $keep) { continue }
        $inf = Join-Path $env:SystemRoot "INF\$oem"
        if (-not (Select-String -Path $inf -SimpleMatch $deviceId -Quiet)) { continue }
        if ($WhatIf) { "WhatIf: would delete $oem ($ver) from the driver store."; continue }
        "Deleting $oem ($ver) from the driver store."
        pnputil /delete-driver $oem | Select-Object -Last 1
    }
}

"Device:  $($device.FriendlyName) ($($device.InstanceId))"
"Bound:   $current"
"Newest:  $($newest.Version)  ($($newest.Inf))"
if ([version]$current -ge $newest.Version) {
    "Already on the newest driver."
    if ($RemoveOlder) { Remove-OlderIntelPackages $newest.Version }
    return
}
if ($WhatIf) {
    "WhatIf: would bind $($newest.Version)."
    if ($RemoveOlder) { "WhatIf: then delete older iigd_dch packages for $deviceId." }
    return
}

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class NewDev {
    [DllImport("newdev.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr hwnd, string hardwareId, string infPath, uint flags, out bool rebootRequired);
}
"@
$reboot = $false
# INSTALLFLAG_FORCE (1): use this package although the OEM one ranks higher.
if (-not [NewDev]::UpdateDriverForPlugAndPlayDevicesW([IntPtr]::Zero, $deviceId, $newest.Inf, 1, [ref]$reboot)) {
    $code = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    throw ("UpdateDriverForPlugAndPlayDevices failed: 0x{0:X8}" -f $code)
}
Start-Sleep 5
$now = (Get-CimInstance Win32_VideoController | Where-Object { $_.PNPDeviceID -eq $device.InstanceId }).DriverVersion
"Now bound: $now$(if ($reboot) { ' (reboot required)' })"
if ($RemoveOlder -and [version]$now -ge $newest.Version) { Remove-OlderIntelPackages $newest.Version }

# Windows Update put the OEM driver back last time. This policy stops driver
# updates from coming with quality updates; it is only reported here.
$policy = Get-ItemProperty "HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate" -Name ExcludeWUDriversInQualityUpdate -ErrorAction SilentlyContinue
if ($policy.ExcludeWUDriversInQualityUpdate -ne 1) {
    Write-Warning "Windows Update may replace this driver again. To stop it: Group Policy > Windows Update > 'Do not include drivers with Windows Updates'."
}
