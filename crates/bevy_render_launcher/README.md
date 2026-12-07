# bevy_render_launcher

A small pre-launch menu for Bevy games, like a store launcher's "launch
options" dialog: it lists the graphics cards and graphics APIs it finds on the
player's machine, lets the player pick one, and starts the game on it.

The game needs no code for this. The launcher sets `WGPU_BACKEND` and
`WGPU_ADAPTER_NAME` for the game's process, and Bevy reads both when it
creates its renderer.

## Use it in your game

1. Build the launcher: `cargo build --release -p bevy_render_launcher`
   (the binary is `launcher`, `launcher.exe` on Windows).
2. Put it next to your game's executable with a `launcher.toml`:

   ```toml
   title = "My Game"
   game = "my_game"               # relative to the launcher; .exe added on Windows
   args = []                      # always passed to the game
   backends = ["vulkan", "dx12", "metal"]  # what your game supports, in menu order
   preferred_backend = "vulkan"   # selected by default, marked "recommended"
   hide_console = true            # no console window for a console-subsystem game
   log = true                     # what the game prints goes to game.log (see below)

   [notes]                        # optional line under each API
   dx12 = "Adds XeSS and FSR 4."

   [[modes]]                      # optional: one more button next to Play
   label = "Benchmark"
   args = ["--benchmark"]         # added to the game's arguments
   hint = "Measures the frame rate and shows the result."

   [env]                          # optional: environment variables for the game
   BEVY_RENDER_TARGETS_LOCK = "dlss,solari"  # e.g. render targets this game does not offer
   ```

   Backends: `vulkan`, `dx12`, `metal`, `gl`. One file serves every
   platform: APIs the OS cannot have are left out (DX12 outside Windows,
   Metal outside macOS, Vulkan on macOS). Without `backends`, the platform's
   usual ones are offered (Vulkan and DX12 on Windows, Metal on macOS, Vulkan
   on Linux).
3. Ship the launcher as the thing players start.

## What players get

- Every GPU wgpu finds right now, dedicated GPUs first, with the APIs it was
  found on and the driver version. Software renderers (WARP, llvmpipe) are
  left out. A GPU that comes and goes (an external GPU, a laptop's MUX switch)
  is listed when it is there and not otherwise; nothing is per-machine.
- An API the selected GPU does not have is greyed out.
- "Don't ask again" starts the game straight away next time, as long as that
  GPU and API are still there; otherwise the menu comes back.
- With nothing to choose (one GPU found with one API, as on a Mac, or no GPU
  at all) the game starts straight away; the menu appears only when there is
  a choice.
- A button for each of your `modes` (a benchmark, a safe mode) next to Play.
  They are in the menu only, so give the game its own way in for players who
  never see the menu.
- Hold Shift while starting the launcher (Windows, macOS), or pass
  `--choose`, to see the menu anyway.
- The last pick is kept in `%APPDATA%\<title>\launcher-choice.toml`
  (`~/.config/<title>/` on Linux, `~/Library/Application Support/<title>/` on
  macOS).

- What the game prints (Bevy's log, and a panic with its backtrace) is
  written to `game.log` in that same folder, without colour codes. The run
  before it is kept as `game.previous.log`. This is the file to ask a player
  for. `log = false` in `launcher.toml` leaves the game's output alone.

Other arguments are passed on to the game. `launcher --list` prints what it
detects (in a release build, which has no console, redirect it:
`launcher --list > gpus.txt`).

## How GPUs are matched

The same GPU can have a different name on DX12 and Vulkan, so GPUs are merged
by PCI vendor and device id, and each API keeps its own adapter name for
`WGPU_ADAPTER_NAME`. Bevy matches that name as a case-insensitive substring
and falls back to its own pick if it is not found, so the game always starts.
Two identical GPUs show as one; `WGPU_ADAPTER_NAME` cannot tell them apart.

## Library

The crate is also a library (`detect`, `LauncherConfig`, `Choice`, `launch`,
`log_path`) if you want your own menu around the same detection.

wgpu must be the version your Bevy uses (30 for Bevy 0.20) so the adapter
names match. The menu draws with OpenGL (eframe's glow renderer) so it does
not open a device on the GPUs it lists.
