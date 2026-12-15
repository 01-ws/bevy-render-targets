# Runs the development build as a player would start the game: the demo, which opens on its
# main menu. The graphics API and GPU are chosen in the demo (main menu > SYSTEM, or Display
# in a scene); a change starts it again on the new choice.
#
#   play.cmd
#
# It is the development build, brought up to date first, so what is in the tree is what
# runs: a build older than the packs' manifests reads none of what they added and leaves
# those demos out. It finds the packs in this tree's packs folder. Nothing is packaged and
# nothing is copied.
$root = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $root 'target\debug'
$game = Join-Path $bin 'demo.exe'
# Half the cores, below normal priority: the desktop stays usable while it builds.
# Cargo and the compilers take this shell's priority; the game is started at normal.
$jobs = [Math]::Max(1, [int]([Environment]::ProcessorCount / 2))
$shell = Get-Process -Id $PID
$shell.PriorityClass = 'BelowNormal'
Push-Location $root
try {
    & cargo build -p demo --features 'dev-api,full' -j "$jobs"
    if ($LASTEXITCODE -ne 0) {
        Write-Host "The build failed: cargo build -p demo --features dev-api,full"
        exit $LASTEXITCODE
    }
} finally {
    Pop-Location
    $shell.PriorityClass = 'Normal'
}
Write-Host ("Development build of {0:yyyy-MM-dd HH:mm}" -f (Get-Item $game).LastWriteTime)
# The game looks for assets/ and packs/ under this folder, not beside its own executable.
$env:BEVY_ASSET_ROOT = $root.Replace('\', '/')
& $game
exit $LASTEXITCODE
