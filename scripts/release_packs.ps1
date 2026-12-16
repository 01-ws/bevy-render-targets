# Releases what `brt-pack publish` wrote (docs/packs.md, "Publishing") on GitHub, in one
# public repository. Each demo is released on its own:
#
#   1. its folder <id>/ (manifest, pictures, a readme) as its latest version has them,
#      tagged <id>-v<version>;
#   2. that version's release: its sealed file and its update, as the release's assets;
#   3. its releases' file, <id>/releases-v1.json, once every version it lists is released.
#
# Then the catalog, catalog-v2.json at the top, only when its list of demos changed. The
# first catalog, catalog.json (format 1), is left as the builds that read it last saw it.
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
if (-not $token -and -not $WhatIf) { throw "GH_TOKEN is not set: a classic token of the publishing account with public_repo" }
$headers = @{ Authorization = "Bearer $token"; Accept = "application/vnd.github+json"; "X-GitHub-Api-Version" = "2022-11-28" }
$full = "$Org/$Repo"

# The catalog, and each demo's releases (the latest first), as publish wrote them.
$catalog = ((Get-Content (Join-Path $Out "catalog-v2.json") -Raw | ConvertFrom-Json).body | ConvertFrom-Json)
$demos = foreach ($demo in $catalog.demos) {
    $file = Join-Path $Out "packs\$($demo.id)\releases-v1.json"
    $releases = ((Get-Content $file -Raw | ConvertFrom-Json).body | ConvertFrom-Json)
    [pscustomobject]@{ id = $demo.id; name = $demo.name; file = $file; releases = @($releases.releases); sequence = $releases.sequence }
}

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

# A version's files as publish wrote them, if they are on this machine.
function Get-VersionFolder($demo, $release) {
    $folder = Join-Path $Out "packs\$($demo.id)\$($release.version)"
    if (Test-Path (Join-Path $folder "pack.toml")) { return $folder }
    return $null
}

# The repository, created if need be, and a clone of it with this repository's identity.
if (-not $WhatIf -and -not (Invoke-GitHub GET "/repos/$full")) {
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
if ($WhatIf -and -not (Test-Path $Clone)) { return }
if (-not $WhatIf) {
    git -C $Clone config user.name $name
    git -C $Clone config user.email $email
    git -C $Clone checkout --quiet -B main 2>$null
    git -C $Clone pull --quiet --ff-only origin main 2>$null
}

# 1. Each demo's folder, as its latest version has it, for the versions not tagged yet.
$new = @()
foreach ($demo in $demos) {
    $latest = $demo.releases[0]
    $tag = "$($demo.id)-v$($latest.version)"
    if (git -C $Clone tag --list $tag) { continue }
    $folder = Get-VersionFolder $demo $latest
    if (-not $folder) { throw "$tag is not released and its files are not in $Out" }
    $new += [pscustomobject]@{ demo = $demo; release = $latest; tag = $tag; folder = $folder }
    if ($WhatIf) { Write-Host "would write $($demo.id)/ for $tag"; continue }
    $dir = Join-Path $Clone $demo.id
    # The folder as this version has it; its releases' file is put back in step 3.
    Get-ChildItem $dir -Force -ErrorAction SilentlyContinue | Where-Object { $_.Name -ne "releases-v1.json" } | Remove-Item -Recurse -Force
    Get-ChildItem $folder -Recurse -File | Where-Object { $_.Extension -notin ".pak", ".brtpatch" } | ForEach-Object {
        $relative = $_.FullName.Substring((Resolve-Path $folder).Path.Length + 1)
        $to = Join-Path $dir $relative
        New-Item -ItemType Directory -Force (Split-Path $to -Parent) | Out-Null
        Copy-Item $_.FullName $to
    }
    $manifest = Get-Content (Join-Path $folder "pack.toml") -Raw
    $license = if ($manifest -match '(?m)^license\s*=\s*"([^"]*)"') { $Matches[1] } else { "see pack.toml" }
    $tagline = if ($manifest -match '(?m)^tagline\s*=\s*"([^"]*)"') { $Matches[1] } else { "" }
    $card = if ($manifest -match '(?m)^card\s*=\s*"([^"]*)"') { "![$($demo.name)]($($Matches[1]))`n`n" } else { "" }
    $rows = ($demo.releases | ForEach-Object {
        "| $($_.version) | $($_.published) | $("{0:N0}" -f ($_.size / 1MB)) MB | $($_.needs -join ', ') |"
    }) -join "`n"
    @"
# $($demo.name)

$card$tagline

Released versions (``releases-v1.json``, signed); a build takes the latest one it opens.
Licence: ``$license`` (pack.toml).

| Version | Published | Sealed | Needs |
| --- | --- | --- | --- |
$rows
"@ | Set-Content -Encoding utf8 (Join-Path $dir "README.md")
}

# The repository's readme: the demos and their latest versions.
if (-not $WhatIf) {
    @"
# Official scene packs for the bevy-render-targets demo

The [bevy-render-targets](https://github.com/$Org/bevy-render-targets) demo reads
``catalog-v2.json`` when it starts: the publisher's demos, and where each one's releases
are. Each demo's folder holds its manifest and pictures as its latest version has them, and
``releases-v1.json``: every version still released, what each needs of the build that opens
it, its sealed file, size, SHA-256 and updates. A build takes, for each demo, the latest
version it opens. Releasing one demo changes that demo's folder and nothing else.

The packs are sealed (encrypted and signed) and are the assets of this repository's
releases, one release per demo and version (``<id>-v<version>``). They open in the
publisher's builds of the demo. ``catalog.json`` is the first catalog (format 1), kept as it
was for the builds that read it.

| Demo | Latest | Sealed | Needs |
| --- | --- | --- | --- |
$(($demos | ForEach-Object { $r = $_.releases[0]; "| [$($_.name)]($($_.id)/) | $($r.version) | $("{0:N0}" -f ($r.size / 1MB)) MB | $($r.needs -join ', ') |" }) -join "`n")
"@ | Set-Content -Encoding utf8 (Join-Path $Clone "README.md")
    git -C $Clone add -A
    git -C $Clone diff --cached --quiet
    if ($LASTEXITCODE -ne 0) {
        git -C $Clone commit --quiet -m "Demos: $(($new | ForEach-Object { $_.tag }) -join ', ')"
        Assert-Git "commit the demos' folders"
    }
}
# Each new version's tag, on the commit that has its folder as released.
foreach ($one in $new) {
    Invoke-Step "tag $($one.tag)" { git -C $Clone tag $one.tag; Assert-Git "tag $($one.tag)" }
}
Invoke-Step "push main and the tags" {
    git -C $Clone push --quiet origin main 2>&1 | Out-Null; Assert-Git "push main"
    git -C $Clone push --quiet origin --tags 2>&1 | Out-Null; Assert-Git "push the tags"
}

# 2. The releases: each version on this machine, its sealed file and its update.
foreach ($demo in $demos) {
    foreach ($release in $demo.releases) {
        $folder = Get-VersionFolder $demo $release
        if (-not $folder) { continue }
        $tag = "$($demo.id)-v$($release.version)"
        $assets = @(Get-ChildItem $folder -File | Where-Object { $_.Extension -in ".pak", ".brtpatch" })
        if ($WhatIf) { Write-Host "would release $tag ($($assets.Count) file(s)) if it is not released"; continue }
        $existing = Invoke-GitHub GET "/repos/$full/releases/tags/$tag"
        # An upload that was cut off leaves an asset that is not "uploaded": it goes, and is sent again.
        if ($existing) {
            foreach ($broken in @($existing.assets | Where-Object { $_.state -ne "uploaded" })) {
                Invoke-GitHub DELETE "/repos/$full/releases/assets/$($broken.id)" | Out-Null
                Write-Host "  removed an unfinished upload of $($broken.name)"
            }
            $existing = Invoke-GitHub GET "/repos/$full/releases/tags/$tag"
        }
        $missing = @($assets | Where-Object { -not $existing -or $existing.assets.name -notcontains $_.Name })
        if ($existing -and -not $missing.Count) { Write-Host "$tag is released already"; continue }
        Write-Host "release $tag ($($missing.Count) file(s), $("{0:N0}" -f (($missing | Measure-Object Length -Sum).Sum / 1MB)) MB)"
        if (-not $existing) {
            $existing = Invoke-GitHub POST "/repos/$full/releases" @{
                tag_name = $tag; name = "$($demo.name) $($release.version)"
                body = "Sealed pack ``$($demo.id)`` $($release.version). SHA-256 ``$($release.sha256)``. Needs: $($release.needs -join ', ')."
            }
        }
        foreach ($asset in $missing) {
            # curl streams the file; the token goes in a header file, never on the command line.
            $auth = New-TemporaryFile
            Set-Content -Path $auth -Value "Authorization: Bearer $token" -NoNewline
            try {
                $url = "https://uploads.github.com/repos/$full/releases/$($existing.id)/assets?name=$($asset.Name)"
                & curl.exe --fail --silent --show-error -X POST -H "@$($auth.FullName)" `
                    -H "Content-Type: application/octet-stream" --upload-file "$($asset.FullName)" $url | Out-Null
                if ($LASTEXITCODE -ne 0) { throw "uploading $($asset.Name) failed" }
                Write-Host "  uploaded $($asset.Name)"
            } finally { Remove-Item $auth -Force }
        }
    }
}

# 3. Each demo's releases' file, now that what it lists is released; then the catalog,
#    only when its list of demos changed.
foreach ($demo in $demos) {
    Invoke-Step "write $($demo.id)/releases-v1.json (sequence $($demo.sequence))" {
        Copy-Item $demo.file (Join-Path $Clone "$($demo.id)\releases-v1.json") -Force
    }
}
Invoke-Step "write catalog-v2.json (sequence $($catalog.sequence))" {
    Copy-Item (Join-Path $Out "catalog-v2.json") (Join-Path $Clone "catalog-v2.json") -Force
}
if (-not $WhatIf) {
    git -C $Clone add -A
    git -C $Clone diff --cached --quiet
    if ($LASTEXITCODE -ne 0) {
        git -C $Clone commit --quiet -m "Releases: $(($demos | ForEach-Object { "$($_.id) $($_.releases[0].version)" }) -join ', ')"
        git -C $Clone push --quiet origin main 2>&1 | Out-Null; Assert-Git "push the releases"
    }
}
