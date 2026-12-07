# Fetches the vendor SDK files this workspace can use into vendor\ (git-ignored):
#
#   powershell -ExecutionPolicy Bypass -File scripts\fetch_vendor_sdks.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\fetch_vendor_sdks.ps1 -Only fsr,xess
#
#   fsr    AMD FSR SDK 2.4.0       254 MB   amd_fidelityfx_upscaler_dx12.dll, amd_fidelityfx_loader_dx12.dll
#   xess   Intel XeSS SDK 3.0.2     77 MB   libxess.dll
#   dlss   NVIDIA DLSS SDK 310.9.16 115 MB  nvngx_dlss.dll, nvngx_dlssg.dll, nvngx_dlssd.dll
#
# The SDKs are not part of this repository and are not ours to pass on. Each
# comes from its vendor, from the vendor's own GitHub repository, under the
# vendor's licence, which you accept by downloading and using it. Read it
# before you ship a runtime DLL:
#
#   vendor\FidelityFX-SDK-2.4.0\docs\license.md
#   vendor\XeSS_SDK_3.0.2\LICENSE.txt
#   vendor\DLSS-310.9.16\LICENSE.txt
#
# Every file the game loads is checked against the hash of the one this
# workspace was validated with. Getting the files by hand does the same; see
# vendor\README.md. `cargo xtask dist` and scripts\stage_vendor_runtimes.ps1
# look in vendor\.

param(
    [string[]]$Only = @("fsr", "xess", "dlss"),
    [string]$Vendor = (Join-Path (Split-Path -Parent $PSScriptRoot) "vendor")
)

$ErrorActionPreference = "Stop"

# An SDK is either one archive (`Url`, `Zip`) or a list of single files
# (`Base`, `Downloads`). `Files` are the ones the game loads, with a SHA-256
# (64 digits) or the id git gives the file in the vendor's repository (40).
$Sdks = @{
    fsr = @{
        Name = "AMD FSR SDK 2.4.0"
        # The tag's source archive: AMD attaches no file to the release.
        Url = "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/archive/refs/tags/v2.4.0.zip"
        Zip = "FidelityFX-SDK-v2.4.0.zip"
        # GitHub builds source archives on request, so the archive has no
        # fixed hash; the DLLs taken from it are checked instead.
        ZipSha256 = $null
        # The archive has this folder at its top; XeSS's has none.
        Folder = "FidelityFX-SDK-2.4.0"
        ExtractInto = ""
        Files = @{
            "Kits\FidelityFX\signedbin\amd_fidelityfx_upscaler_dx12.dll" = "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace"
            "Kits\FidelityFX\signedbin\amd_fidelityfx_loader_dx12.dll" = "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb"
        }
    }
    xess = @{
        Name = "Intel XeSS SDK 3.0.2"
        Url = "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip"
        Zip = "XeSS_SDK_3.0.2.zip"
        ZipSha256 = "88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"
        Folder = "XeSS_SDK_3.0.2"
        ExtractInto = "XeSS_SDK_3.0.2"
        Files = @{
            "bin\libxess.dll" = "251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7"
        }
    }
    dlss = @{
        Name = "NVIDIA DLSS SDK 310.9.16 (runtime DLLs)"
        # Single files from the tag. The static library the `dlss` feature
        # links is downloaded by the build itself (crates\bevy_upscalers\build.rs).
        Base = "https://raw.githubusercontent.com/NVIDIA/DLSS/v310.9.16/"
        Downloads = @(
            "LICENSE.txt",
            "lib/Windows_x86_64/rel/nvngx_dlss.dll",
            "lib/Windows_x86_64/rel/nvngx_dlssg.dll",
            "lib/Windows_x86_64/rel/nvngx_dlssd.dll"
        )
        Folder = "DLSS-310.9.16"
        Files = @{
            "LICENSE.txt" = "d4216e39ebef5f9b50a6712ebb37beeb5379862a67733a9999c651f21592aaf0"
            "lib\Windows_x86_64\rel\nvngx_dlss.dll" = "23c4672e4a31ef303e8f98ff4f0d146bd1718ccf"
            "lib\Windows_x86_64\rel\nvngx_dlssg.dll" = "71b8070cdced79e8df3414060337c84d91e38422"
            "lib\Windows_x86_64\rel\nvngx_dlssd.dll" = "36efb7890a7f5754935647c6b3510e21a096512f"
        }
    }
}

function Get-Sha256([string]$Path) {
    (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

# The id git gives a file: SHA-1 of "blob <length>\0" followed by the file.
function Get-GitBlobId([string]$Path) {
    $sha1 = [System.Security.Cryptography.SHA1]::Create()
    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $header = [System.Text.Encoding]::ASCII.GetBytes("blob $($stream.Length)`0")
        [void]$sha1.TransformBlock($header, 0, $header.Length, $null, 0)
        $buffer = New-Object byte[] 1048576
        while (($read = $stream.Read($buffer, 0, $buffer.Length)) -gt 0) {
            [void]$sha1.TransformBlock($buffer, 0, $read, $null, 0)
        }
        [void]$sha1.TransformFinalBlock($buffer, 0, 0)
        return -join ($sha1.Hash | ForEach-Object { $_.ToString("x2") })
    } finally {
        $stream.Dispose()
        $sha1.Dispose()
    }
}

# Whether every file the SDK is fetched for is there with the expected hash.
function Test-Sdk($Sdk, [string]$Folder) {
    foreach ($file in $Sdk.Files.GetEnumerator()) {
        $path = Join-Path $Folder $file.Key
        if (-not (Test-Path -LiteralPath $path)) { return $false }
        $actual = if ($file.Value.Length -eq 40) { Get-GitBlobId $path } else { Get-Sha256 $path }
        if ($actual -ne $file.Value) { return $false }
    }
    return $true
}

# To a .part name, so a download that was cut off is not taken for the file.
function Get-File([string]$Url, [string]$Path) {
    & $Curl --location --fail --silent --show-error --output "$Path.part" $Url
    if ($LASTEXITCODE -ne 0) { throw "downloading $Url failed (curl exit code $LASTEXITCODE)" }
    Move-Item -LiteralPath "$Path.part" -Destination $Path -Force
}

# Windows' own curl and tar, by path: with Git's tools first on PATH,
# `tar.exe` is GNU tar, which reads neither zips nor `C:\` paths.
$Curl = Join-Path $env:SystemRoot "System32\curl.exe"
$Tar = Join-Path $env:SystemRoot "System32\tar.exe"
foreach ($tool in $Curl, $Tar) {
    if (-not (Test-Path -LiteralPath $tool)) {
        throw "$tool is required (curl and tar come with Windows 10 1803 and later)."
    }
}
# `powershell -File ... -Only fsr,xess` passes one string; split it here.
$Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim().ToLowerInvariant() } | Where-Object { $_ })
foreach ($key in $Only) {
    if (-not $Sdks.ContainsKey($key)) { throw "-Only: '$key' is not one of fsr, xess, dlss." }
}
New-Item -ItemType Directory -Force -Path $Vendor | Out-Null

foreach ($key in $Only) {
    $sdk = $Sdks[$key]
    $folder = Join-Path $Vendor $sdk.Folder
    if (Test-Sdk $sdk $folder) {
        Write-Output "$($sdk.Name): already in $folder"
        continue
    }

    if ($sdk.Downloads) {
        foreach ($file in $sdk.Downloads) {
            $path = Join-Path $folder ($file -replace '/', '\')
            if (Test-Path -LiteralPath $path) { continue }
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
            Write-Output "$($sdk.Name): downloading $file"
            Get-File ($sdk.Base + $file) $path
        }
    } else {
        $zip = Join-Path $Vendor $sdk.Zip
        if (-not (Test-Path -LiteralPath $zip)) {
            Write-Output "$($sdk.Name): downloading $($sdk.Url)"
            Get-File $sdk.Url $zip
        }
        if ($sdk.ZipSha256 -and (Get-Sha256 $zip) -ne $sdk.ZipSha256) {
            throw "$($sdk.Name): $zip does not have the expected SHA-256 ($($sdk.ZipSha256)). Delete it and run again."
        }
        $into = Join-Path $Vendor $sdk.ExtractInto
        New-Item -ItemType Directory -Force -Path $into | Out-Null
        Write-Output "$($sdk.Name): extracting to $folder"
        & $Tar -xf $zip -C $into
        if ($LASTEXITCODE -ne 0) { throw "$($sdk.Name): extracting $zip failed (tar exit code $LASTEXITCODE)" }
    }

    if (-not (Test-Sdk $sdk $folder)) {
        throw "$($sdk.Name): the files in $folder are missing or are not the ones this workspace was validated with. Delete the folder and run again."
    }
    if ($sdk.Zip) { Remove-Item -LiteralPath (Join-Path $Vendor $sdk.Zip) }
    Write-Output "$($sdk.Name): ready in $folder"
}

Write-Output ""
Write-Output "Next: scripts\stage_vendor_runtimes.ps1 copies the DLLs next to development builds;"
Write-Output "cargo xtask dist takes them from vendor\ by itself."
