brt-demo (the bevy-render-targets demo)

Start the demo: demo.exe on Windows, brt-demo.app on macOS. It opens on its
main menu. Pick a demo there, then Run demo. The scenes are packs installed
into the packs folder next to the demo.

Graphics card and graphics API: SYSTEM, at the top right of the main menu.
The Graphics API and GPU rows are there only when this machine has a choice
(on a Mac with one graphics card there is none). They are not in a scene's
settings: the API and GPU do not change while a demo runs. A change starts
the demo again on the new choice and is kept for the next start. At start: "Use this choice" starts on it;
"Ask each time" opens the main menu on SYSTEM first. The choice is kept in
device.toml in the folder named below; delete that file to let the demo pick
again.

Benchmark: Benchmark in the main menu, or Esc > Run benchmark in a scene. It
measures with the settings as they are, for 20 seconds, and shows the
average and 1% low frame rate. The result is also saved, with a screenshot,
where screenshots go (benchmark.jsonl). Esc cancels it. demo --benchmark
measures the first installed demo of the main menu.

In a scene: Esc opens the Esc menu (Resume, Run benchmark, Main menu, Quit
to desktop). H hides the menu bar, F1 toggles the performance overlay, N
swaps day and night. L switches between the usual lighting and Solari.
Solari is raytraced: it needs a GPU with ray tracing, and Vulkan on Windows.
It is slow, and grainy until a Denoiser is picked in the Graphics menu. F12
saves a screenshot (into a screenshots folder next to the game; on macOS into
Pictures/brt-demo). Alt+Enter toggles fullscreen.

If something goes wrong, the game's log of the last run is game.log in
%APPDATA%\brt-demo (Windows), ~/Library/Application Support/brt-demo (macOS) or
~/.config/brt-demo (Linux); game.previous.log is the run before.

FSR 4, XeSS and DLSS need runtime DLLs from AMD, Intel and NVIDIA next to the
game. A package may come without them; the settings then list only what is
there (FSR 1 and FSR 3.1 are built in). See THIRD_PARTY_LICENSES.md.
