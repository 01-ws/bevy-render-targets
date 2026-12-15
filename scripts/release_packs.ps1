# Releases what `brt-pack publish` wrote (docs/packs.md, "Publishing") on GitHub, in one
# public repository: each pack's manifest, pictures and a readme in its folder <id>/,
# tagged <id>-v<version>, with its sealed file and its update as that release's assets;
# then the catalog, catalog.json at the top, once everything it names is released.
#
#   powershell -ExecutionPolicy Bypass -File scripts\release_packs.ps1 -Org 01-ws
#   powershell -ExecutionPolicy Bypass -File scripts\release_packs.ps1 -Org 01-ws -WhatIf
#
# Git pushes over SSH, as for this repository. Creating the repository and the releases
# goes through GitHub's REST API, with a token of the publishing account in GH_TOKEN (the
# process's, or the user's environment variable): a classic token with `public_repo` only.
# The token is read, never printed. Commits are made with this repository's own git
# identity. What is released already is left as it is: running it again releases only new
# versions and pushes only what changed.

param(
    [Parameter(Mandatory = $true)][string]$Org,
    [string]$Repo = "bevy-render-targets-demos",
    [string]$Out = "dist\cdn",
    [string]$Clone = "",
    [switch]$WhatIf
)
# Not "Stop": Windows PowerShell turns git's notices on stderr into errors. Failures are
# checked where they matter (Assert-Git; the REST calls throw).
$ErrorActionPreference = "Continue"
function Assert-Git([string]$what) { if ($LASTEXITCODE -ne 0) { throw "git: $what failed" } }
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
if (-not $Clone) { $Clone = Join-Path (Split-Path $root -Parent) $Repo }
$name = (git config user.name).Trim()
$email = (git config user.email).Trim()
$token = if ($env:GH_TOKEN) { $env:GH_TOKEN } else { [Environment]::GetEnvironmentVariable("GH_TOKEN", "User") }
if (-not $token) { throw "GH_TOKEN is not set: a classic token of the publishing account with public_repo" }
$headers = @{ Authorization = "Bearer $token"; Accept = "application/vnd.github+json"; "X-GitHub-Api-Version" = "2022-11-28" }
$full = "$Org/$Repo"
$signed = Get-Content (Join-Path $Out "catalog.json") -Raw | ConvertFrom-Json
$catalog = $signed.body | ConvertFrom-Json

# GitHub's REST API: the answer, or $null for 404.
function Invoke-GitHub([string]$method, [string]$path, $body = $null) {
    $arguments = @{ Method = $method; Uri = "https://api.github.com$path"; Headers = $headers }
    if ($body) { $arguments.Body = ($body | ConvertTo-Json); $arguments.ContentType = "application/json" }
    try { return Invoke-RestMethod @arguments }
    catch {
        if ($_.Exception.Response -and [int]$_.Exception.Response.StatusCode -eq 404) { return $null }
        throw
    }
}

function Invoke-Step([string]$what, [scriptblock]$do) {
    if ($WhatIf) { Write-Host "would $what" } else { Write-Host $what; & $do }
}

# The repository, created if need be, and a clone of it with this repository's identity.
if (-not (Invoke-GitHub GET "/repos/$full")) {
    Invoke-Step "create $full (public)" {
        Invoke-GitHub POST "/orgs/$Org/repos" @{
            name = $Repo; private = $false; has_wiki = $false; has_projects = $false
            description = "Official scene packs for the bevy-render-targets demo: sealed, signed, released here"
        } | Out-Null
    }
}
if (-not (Test-Path (Join-Path $Clone ".git"))) {
    Invoke-Step "clone $full into $Clone" { git clone --quiet "git@github.com:$full.git" $Clone 2>&1 | Out-Null; Assert-Git "clone" }
}
if ($WhatIf -and -not (Test-Path $Clone)) { $catalog.packs | ForEach-Object { Write-Host "would release $($_.id)-v$($_.version)" }; return }
git -C $Clone config user.name $name
git -C $Clone config user.email $email
git -C $Clone checkout --quiet -B main 2>$null
git -C $Clone pull --quiet --ff-only origin main 2>$null

# 1. Each pack's folder: what a menu shows before the download.
foreach ($pack in $catalog.packs) {
    $folder = Join-Path $Out "packs\$($pack.id)\$($pack.version)"
    $dir = Join-Path $Clone $pack.id
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
    Get-ChildItem $folder -Recurse -File | Where-Object { $_.Extension -notin ".pak", ".brtpatch" } | ForEach-Object {
        $relative = $_.FullName.Substring((Resolve-Path $folder).Path.Length + 1)
        $to = Join-Path $dir $relative
        New-Item -ItemType Directory -Force (Split-Path $to -Parent) | Out-Null
        Copy-Item $_.FullName $to
    }
    $manifest = Get-Content (Join-Path $folder "pack.toml") -Raw
    $license = if ($manifest -match '(?m)^license\s*=\s*"([^"]*)"') { $Matches[1] } else { "see pack.toml" }
    $tagline = if ($manifest -match '(?m)^tagline\s*=\s*"([^"]*)"') { $Matches[1] } else { "" }
    $card = if ($manifest -match '(?m)^card\s*=\s*"([^"]*)"') { "![$($pack.name)]($($Matches[1]))`n`n" } else { "" }
    @"
# $($pack.name)

$card$tagline

Version $($pack.version): ``$($pack.id).pak``, $("{0:N1}" -f ($pack.size / 1MB)) MB, SHA-256 ``$($pack.sha256)``,
in the release ``$($pack.id)-v$($pack.version)``. Licence: ``$license`` (pack.toml).
"@ | Set-Content -Encoding utf8 (Join-Path $dir "README.md")
}
@"
# Official scene packs for the bevy-render-targets demo

Each folder is one pack as the demo's main menu shows it before it is downloaded: its
manifest and pictures. The packs themselves are sealed (encrypted and signed) and are the
assets of this repository's releases, one release per pack and version (``<id>-v<version>``).
They open in the publisher's builds of the
[bevy-render-targets](https://github.com/$Org/bevy-render-targets) demo, which read
``catalog.json`` when they start, to offer the packs to download and the updates to those
installed.

| Pack | Version | Sealed |
| --- | --- | --- |
$(($catalog.packs | ForEach-Object { "| [$($_.name)]($($_.id)/) | $($_.version) | $("{0:N0}" -f ($_.size / 1MB)) MB |" }) -join "`n")
"@ | Set-Content -Encoding utf8 (Join-Path $Clone "README.md")

git -C $Clone add -A
git -C $Clone diff --cached --quiet
if ($LASTEXITCODE -ne 0) {
    Invoke-Step "commit the packs' folders" { git -C $Clone commit --quiet -m "Packs: $(($catalog.packs | ForEach-Object { "$($_.id) $($_.version)" }) -join ', ')" }
}
# Each version's tag, on the commit that has its folder as released.
foreach ($pack in $catalog.packs) {
    $tag = "$($pack.id)-v$($pack.version)"
    if (-not (git -C $Clone tag --list $tag)) { git -C $Clone tag $tag }
}
Invoke-Step "push main and the tags" {
    git -C $Clone push --quiet origin main 2>&1 | Out-Null; Assert-Git "push main"
    git -C $Clone push --quiet origin --tags 2>&1 | Out-Null; Assert-Git "push the tags"
}

# 2. The releases: each pack's sealed file and the update from the version before.
foreach ($pack in $catalog.packs) {
    $tag = "$($pack.id)-v$($pack.version)"
    $folder = Join-Path $Out "packs\$($pack.id)\$($pack.version)"
    $assets = @(Get-ChildItem $folder -File | Where-Object { $_.Extension -in ".pak", ".brtpatch" })
    $release = Invoke-GitHub GET "/repos/$full/releases/tags/$tag"
    # An upload that was cut off leaves an asset that is not "uploaded": it goes, and is sent again.
    if ($release) {
        foreach ($broken in @($release.assets | Where-Object { $_.state -ne "uploaded" })) {
            Invoke-GitHub DELETE "/repos/$full/releases/assets/$($broken.id)" | Out-Null
            Write-Host "  removed an unfinished upload of $($broken.name)"
        }
        $release = Invoke-GitHub GET "/repos/$full/releases/tags/$tag"
    }
    $missing = @($assets | Where-Object { -not $release -or $release.assets.name -notcontains $_.Name })
    if ($release -and -not $missing.Count) { Write-Host "$tag is released already"; continue }
    Invoke-Step "release $tag ($($missing.Count) file(s), $("{0:N0}" -f (($missing | Measure-Object Length -Sum).Sum / 1MB)) MB)" {
        if (-not $release) {
            $release = Invoke-GitHub POST "/repos/$full/releases" @{
                tag_name = $tag; name = "$($pack.name) $($pack.version)"
                body = "Sealed pack ``$($pack.id)`` $($pack.version). SHA-256 ``$($pack.sha256)``."
            }
        }
        foreach ($asset in $missing) {
            # curl streams the file; the token goes in a header file, never on the command line.
            $auth = New-TemporaryFile
            Set-Content -Path $auth -Value "Authorization: Bearer $token" -NoNewline
            try {
                $url = "https://uploads.github.com/repos/$full/releases/$($release.id)/assets?name=$($asset.Name)"
                & curl.exe --fail --silent --show-error -X POST -H "@$($auth.FullName)" `
                    -H "Content-Type: application/octet-stream" --upload-file "$($asset.FullName)" $url | Out-Null
                if ($LASTEXITCODE -ne 0) { throw "uploading $($asset.Name) failed" }
                Write-Host "  uploaded $($asset.Name)"
            } finally { Remove-Item $auth -Force }
        }
    }
}

# 3. The catalog, last: it names only what is released.
Copy-Item (Join-Path $Out "catalog.json") (Join-Path $Clone "catalog.json") -Force
git -C $Clone add catalog.json
git -C $Clone diff --cached --quiet
if ($LASTEXITCODE -ne 0) {
    Invoke-Step "commit and push the catalog (sequence $($catalog.sequence))" {
        git -C $Clone commit --quiet -m "Catalog $($catalog.sequence)"
        git -C $Clone push --quiet origin main 2>&1 | Out-Null; Assert-Git "push the catalog"
    }
}
