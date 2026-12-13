# Runs the development build as a player would start the game: the launcher first (pick the
# GPU and the graphics API), then the demo, which opens on its main menu.
#
#   play.cmd
#
# It is the development build, so a change made a minute ago is in it once that build has
# run, and it finds the packs in this tree's packs folder. Nothing is packaged and
# nothing is copied but the launcher's launcher.toml.
$root = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $root 'target\debug'
$launcher = Join-Path $bin 'launcher.exe'
$game = Join-Path $bin 'bistro_demo.exe'
foreach ($exe in @($launcher, $game)) {
    if (-not (Test-Path $exe)) {
        Write-Host "There is no development build of $(Split-Path -Leaf $exe) yet. Build both with:"
        Write-Host '  cargo build -p bistro_demo --features dev-api,full'
        Write-Host '  cargo build -p bevy_render_launcher'
        exit 1
    }
}
Write-Host ("Development build of {0:yyyy-MM-dd HH:mm}" -f (Get-Item $game).LastWriteTime)
# The launcher reads launcher.toml from beside itself.
Copy-Item (Join-Path $root 'crates\bistro_demo\dist\launcher.toml') (Join-Path $bin 'launcher.toml') -Force
# The game looks for assets/ and packs/ under this folder, not beside its own executable.
$env:BEVY_ASSET_ROOT = $root.Replace('\', '/')
& $launcher
exit $LASTEXITCODE
