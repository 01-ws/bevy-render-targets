# bistro_demo

The validation scene for the workspace: the Amazon Lumberyard Bistro exterior
with every implemented target selectable at run time, a settings menu, camera
tooling and a benchmark.

It is not a game. It exists so each AO technique, upscaler, frame generation
mode and lighting path can be compared on the same scene, camera and exposure.

## Run

```powershell
cargo build -p bistro_demo --release
$env:BEVY_ASSET_ROOT = (Get-Location).Path
$env:CARGO_MANIFEST_DIR = $env:BEVY_ASSET_ROOT
.\target\release\bistro_demo.exe
```

Or `powershell -ExecutionPolicy Bypass -File scripts/run_bistro.ps1`, which
sets the same variables and launches the build.

The assets are part of the repository (Git LFS). A clone without them can
rebuild them with `scripts/fetch_bistro.ps1`.

## Controls and settings

The menu bar holds General, Level, Graphics, Display and Debug. Each row lists
only what the GPU and graphics API can run. Keys: `O` cycles AO, `U` cycles the
upscaler, `Y` cycles quality, `F` toggles frame generation, `H` hides the menu
bar, `F1` the performance overlay, `Esc` the pause menu.

`bistro_demo --benchmark` flies the camera tour once and records the average
and 1% low frame rate.

The full control list, environment variables and known limits are in
[docs/bistro.md](../../docs/bistro.md).
