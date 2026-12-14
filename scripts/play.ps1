# Runs the development build as a player would start the game: the launcher first (pick the
# GPU and the graphics API), then the demo, which opens on its main menu.
#
#   play.cmd
#
# It is the development build, brought up to date first, so what is in the tree is what
# runs: a build older than the packs' manifests reads none of what they added and leaves
# those demos out. It finds the packs in this tree's packs folder. Nothing is packaged and
# nothing is copied but the launcher's launcher.toml.
$root = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $root 'target\debug'
$launcher = Join-Path $bin 'launcher.exe'
$game = Join-Path $bin 'bistro_demo.exe'
# Half the cores, below normal priority: the desktop stays usable while it builds.
$jobs = [Math]::Max(1, [int]([Environment]::ProcessorCount / 2))
foreach ($build in @(
        @('build', '-p', 'bistro_demo', '--features', 'dev-api,full', '-j', "$jobs"),
        @('build', '-p', 'bevy_render_launcher', '-j', "$jobs"))) {
    $cargo = Start-Process cargo -ArgumentList $build -WorkingDirectory $root -NoNewWindow -PassThru
    try { $cargo.PriorityClass = 'BelowNormal' } catch { }
    $cargo.WaitForExit()
    if ($cargo.ExitCode -ne 0) {
        Write-Host "The build failed: cargo $($build -join ' ')"
        exit $cargo.ExitCode
    }
}
Write-Host ("Development build of {0:yyyy-MM-dd HH:mm}" -f (Get-Item $game).LastWriteTime)
# The launcher reads launcher.toml from beside itself.
Copy-Item (Join-Path $root 'crates\bistro_demo\dist\launcher.toml') (Join-Path $bin 'launcher.toml') -Force
# The game looks for assets/ and packs/ under this folder, not beside its own executable.
$env:BEVY_ASSET_ROOT = $root.Replace('\', '/')
& $launcher
exit $LASTEXITCODE
