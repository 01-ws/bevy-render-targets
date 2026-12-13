Bistro (Bevy render-targets demo)

Start the launcher: launcher.exe on Windows, Bistro (Bistro.app) on macOS.
Pick the graphics card and graphics API, then Play. The launcher asks every
time. With only one graphics card and API it starts the game at once; hold
Shift while starting it to see the launcher anyway. The game (bistro_demo)
also runs on its own; Bevy then picks the graphics card.

The demo opens on its main menu. Pick a demo there, then Run demo.

Benchmark: the launcher's Benchmark button (it measures the Proving Ground),
Benchmark in the main menu, or Esc > Run benchmark in a scene. It measures
with the settings as they are and shows the average and 1% low frame rate.
In the Bistro it flies the camera tour once (about a minute); in the other
demos it measures for 20 seconds. The result is also saved, with a
screenshot, where screenshots go (benchmark.jsonl). Esc cancels it.

In a scene: Esc opens the Esc menu (Resume, Run benchmark, Main menu, Quit
to desktop). H hides the menu bar, F1 toggles the performance overlay, N
swaps day and night. L switches between the usual lighting and Solari.
Solari is raytraced: it needs a GPU with ray tracing, and Vulkan on Windows.
It is slow, and grainy until a Denoiser is picked in the Graphics menu. F12
saves a screenshot (into a screenshots folder next to the game; on macOS into
Pictures/Bistro). Alt+Enter toggles fullscreen.

If something goes wrong, the game's log of the last run is game.log in
%APPDATA%\Bistro (Windows), ~/Library/Application Support/Bistro (macOS) or
~/.config/Bistro (Linux); game.previous.log is the run before.

The Bistro scene is a derivative of the Amazon Lumberyard Bistro from NVIDIA's
Open Research Content Archive, CC BY 4.0, changed for this demo; see
packs\bistro\ATTRIBUTION.md and packs\bistro\LICENSE.txt.

FSR 4, XeSS and DLSS need runtime DLLs from AMD, Intel and NVIDIA next to the
game. A package may come without them; the settings then list only what is
there (FSR 1 and FSR 3.1 are built in). See THIRD_PARTY_LICENSES.md.
