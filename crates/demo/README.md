# demo

The demo of the workspace: a main menu of demos with every implemented target
selectable at run time, settings menus, camera tooling, a benchmark and a
local API that drives all of it without a person
([docs/dev-api.md](../../docs/dev-api.md)).

It is not a game. It exists so each AO technique, upscaler, frame generation
mode and lighting path can be compared on the same scene, camera and
exposure. Weather, water, scatter and the rest can be seen on real
scenes.

Its demos are packs ([docs/packs.md](../../docs/packs.md)). The Proving
Ground comes with it: three yards made by script, the Range (things that
move, [docs/range.md](../../docs/range.md)), the Gallery (surfaces side by
side, [docs/gallery.md](../../docs/gallery.md)) and the liquids
([docs/liquids.md](../../docs/liquids.md)). It is a test ground: the main
menu lists it only with `--debug` (or `BRT_DEBUG=1`), and it opens by
name at any time; automated runs open on it. The official scene packs
(signed, sealed packs, several converted from Unreal showcase levels) are not
part of the repository: they are installed into `packs/<id>/` next to
`assets/`, by hand until they are hosted on a CDN (`BRT_PACKS=<folder>`
points at another folder). The packs the main menu lists are tiles in the
strip along its foot.

## Run

```powershell
cargo run -p demo --release
```

Or `play.cmd` (`scripts/play.ps1`) on Windows, which builds the demo and the
launcher, sets `BEVY_ASSET_ROOT` to the workspace root and starts the
launcher, as a player would.

`--scene <pack id>` starts in a scene (`proving-ground`, or the id of any
pack installed into `packs/`); without it the demo starts on its main menu,
with no scene. `--debug` lists the Proving Ground in the main menu.

## Controls and settings

The menu bar holds General, Scene, Graphics, Display and Debug. Each row lists
only what the GPU and graphics API can run. Keys: `O` cycles AO, `U` cycles the
upscaler, `Y` cycles quality, `F` toggles frame generation, `H` hides the menu
bar, `F1` the performance overlay, `Esc` the Esc menu (Resume, Run
benchmark, Main menu, Quit to desktop).

The Scene menu holds what a scene has: its cameras, the time of day, the
weather, its layers, and the scatter detail where it has scatter.

`demo --benchmark` measures the frame rate once the scene is loaded
and shows the average and 1% low. Without `--scene` it measures the Proving
Ground. It measures twenty seconds, with the view swaying about its spot;
it is never the camera tour.

The full control list, environment variables and known limits are in
[docs/demo.md](../../docs/demo.md).
