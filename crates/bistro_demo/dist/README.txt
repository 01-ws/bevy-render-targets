Bistro (Bevy render-targets demo)

Start the launcher: launcher.exe on Windows, Bistro (Bistro.app) on macOS.
Pick the graphics card and graphics API, then Play. Tick "Don't ask again" to
skip the menu next time (with only one graphics card and API there is no
menu); hold Shift while starting it to see the menu again. The game
(bistro_demo) also runs on its own; Bevy then picks the graphics card.

Benchmark: the launcher's Benchmark button, or Esc > Run benchmark in the
demo. It flies the camera tour once (about a minute) with the settings as they
are and shows the average and 1% low frame rate. The result is also saved,
with a screenshot, where screenshots go (benchmark.jsonl). Esc cancels it.

In the demo: Esc opens the menu (Resume or Quit to desktop), H hides the
settings panel, F1 toggles the stats, N swaps day and night, L switches
between the usual lighting and Solari (raytraced; needs a GPU with ray
tracing, and Vulkan on Windows; it is slow, and grainy until a Denoiser is
picked in the settings panel), F12 saves a
screenshot (into a screenshots folder next to the game; on macOS into
Pictures/Bistro), Alt+Enter toggles fullscreen.

If something goes wrong, the game's log of the last run is game.log in
%APPDATA%\Bistro (Windows), ~/Library/Application Support/Bistro (macOS) or
~/.config/Bistro (Linux); game.previous.log is the run before.

The Bistro scene is a derivative of the Amazon Lumberyard Bistro from NVIDIA's
Open Research Content Archive, CC BY 4.0, changed for this demo; see
assets\bistro\ATTRIBUTION.md and assets\bistro\LICENSE.txt.

FSR 4, XeSS and DLSS need runtime DLLs from AMD, Intel and NVIDIA next to the
game. A package may come without them; the settings then list only what is
there (FSR 1 and FSR 3.1 are built in). See THIRD_PARTY_LICENSES.md.
