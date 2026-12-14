# bistro_demo

The demo of the workspace: a main menu of demos with every implemented target
selectable at run time, settings menus, camera tooling, a benchmark and a
local API that drives all of it without a person
([docs/dev-api.md](../../docs/dev-api.md)).

It is not a game. It exists so each AO technique, upscaler, frame generation
mode and lighting path can be compared on the same scene, camera and
exposure. Weather, water, scatter and the rest can be seen on real
scenes.

Its demos are packs ([docs/packs.md](../../docs/packs.md)). The Proving
Ground comes with it: two yards made by script, the Range (things that move,
[docs/range.md](../../docs/range.md)) and the Gallery (surfaces side by
side, [docs/gallery.md](../../docs/gallery.md)). The Classroom and Sponza
are downloaded from their publishers by the main menu's Download button. The
Harbour and the Forest come with it, made by the engine from their
manifests and ambientCG's materials. The Bistro is a pack of its own, put
into `packs/` by hand.
All of them are tiles in the strip along the foot of the main menu.

The name is from when the Bistro was its only demo; it is to be renamed
([docs/remaining-work.md](../../docs/remaining-work.md)).

## Run

```powershell
cargo build -p bistro_demo --release
$env:BEVY_ASSET_ROOT = (Get-Location).Path
$env:CARGO_MANIFEST_DIR = $env:BEVY_ASSET_ROOT
.\target\release\bistro_demo.exe
```

Or `powershell -ExecutionPolicy Bypass -File scripts/run_bistro.ps1`, which
sets the same variables and launches the build.

`--scene <pack id>` starts in a scene (`proving-ground`, `harbour`,
`forest`, `classroom`, `bistro`, `sponza`); without it the demo starts
on its main menu, with no scene.

## Controls and settings

The menu bar holds General, Scene, Graphics, Display and Debug. Each row lists
only what the GPU and graphics API can run. Keys: `O` cycles AO, `U` cycles the
upscaler, `Y` cycles quality, `F` toggles frame generation, `H` hides the menu
bar, `F1` the performance overlay, `Esc` the Esc menu (Resume, Run
benchmark, Main menu, Quit to desktop).

The Scene menu holds what a scene has: its cameras, the time of day, the
weather, its layers, and the scatter detail where it has scatter.

`bistro_demo --benchmark` measures the frame rate once the scene is loaded
and shows the average and 1% low. Without `--scene` it measures the Proving
Ground. In the Bistro it flies the camera tour once. The other demos have no
tour yet: there it measures twenty seconds, with the view swaying about its
spot.

The full control list, environment variables and known limits are in
[docs/bistro.md](../../docs/bistro.md).
