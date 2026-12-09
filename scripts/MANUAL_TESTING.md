# Manual testing

## Starting the demo on a chosen GPU and API

`scripts\run_bistro.ps1` builds and starts the demo. The GPU, the API and the
starting state come from environment variables (in a package, the launcher
asks instead):

```powershell
$env:WGPU_ADAPTER_NAME = "AMD"     # part of the adapter's name, any case
$env:WGPU_BACKEND = "dx12"         # vulkan, dx12 or metal
$env:BISTRO_AO = "off"; $env:BISTRO_UPSCALER = "off"; $env:BISTRO_FULLSCREEN = "1"
powershell -ExecutionPolicy Bypass -File scripts\run_bistro.ps1 -NoBuild
```

AO, upscaler, quality and frame generation can be changed live in the
settings panel. `docs/bistro.md` lists every `BISTRO_*` variable.

## Notes

- A GPU that Windows does not enumerate (a laptop's internal GPU while an
  external one is docked, on some machines) cannot be picked; the console
  prints the adapter that was selected.
- Intel Vulkan fullscreen renders, but Windows `PrintWindow`/desktop capture
  returns a black image for that swapchain. Use the in-app FPS counter rather
  than a screenshot for that one.
- Intel DX12 driver `31.x`: FSR 3.1 / FSR 3.1.6 work, XeSS is unavailable.
- Intel DX12 driver `32.x`: XeSS and FSR 3.1 both work (2026-12-05). If the
  GPU hangs (`igfxn` 4101), set `BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS=1`
  to turn FSR and DLSS off there.
- XeSS on Vulkan has the same driver floor as DX12 (Intel `32.x`). It needs
  `FrameGenPlugin` before `DefaultPlugins` and the `wgpu-hal` patch; when it
  is off, the settings panel's reason (and, at debug log level, the line
  `XeSS on Vulkan: ...`) says which extension or feature the device lacks. The
  validation matrix runs `*-vulkan-xess` cells on all three vendors.
- The console prints the selected renderer adapter and FSR availability. If
  the adapter line is not the requested GPU, the adapter name did not match.
- Build first if needed:

```powershell
cargo build -p bistro_demo --release --features full
```

## Upscaler status in the settings panel

Upscalers never stand in for each other. If the selected one cannot run, the
panel says `<name> unavailable - rendering native + TAA.` followed by the
reason from the vendor runtime or the compatibility gate. If it started and
then failed, it says `<name> failed - rendering native.` with the error.
Unavailable upscaler and AO buttons are greyed out.

AO settings only show the sliders of the selected AO technique. Lighting
sliders sit in a collapsible "Lighting" section.

## Scripted benchmarks

No screenshots needed: the demo measures itself and writes a JSON line.

```powershell
# One cell (fresh process, fullscreen, camera 1):
powershell -ExecutionPolicy Bypass -File scripts\bench_bistro.ps1 -Adapter Intel -Backend vulkan -GpuTimings

# Same, with tuning knobs (any BISTRO_* variable from docs/bistro.md):
powershell -ExecutionPolicy Bypass -File scripts\bench_bistro.ps1 -Adapter Intel -Backend vulkan -Env @{ BISTRO_CASCADES = "2" } -Label cascades2

# Full matrix (Intel, NVIDIA, AMD x Vulkan, DX12 x AO sweep + upscaler sweep).
# -GpuSwitch <script> is called per adapter where GPUs have to be switched;
# writes bench.jsonl + matrix.md under
# %TEMP%\bevy-render-targets-runs\bench-<timestamp>.
powershell -ExecutionPolicy Bypass -File scripts\bench_matrix.ps1 -GpuTimings
```

Keep the machine otherwise idle while benchmarking the Iris Xe: it shares its
power budget with the CPU, so a background compile lowers its numbers.

## Intel driver for XeSS

XeSS on the Iris Xe needs Intel's own driver bound to the GPU. Windows Update
replaces Intel's driver with the laptop maker's 2022 driver
(31.0.101.3962), and XeSS then reports `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`.
Check which driver is bound, and bind the newest Intel driver in the store,
from an elevated PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\use_latest_intel_driver.ps1 -WhatIf
powershell -ExecutionPolicy Bypass -File scripts\use_latest_intel_driver.ps1
```

The laptop maker's package still outranks Intel's in the store (it matches the full
hardware id), so any reinstall of the device brings it back. `-RemoveOlder`
deletes older Intel base packages for this GPU from the store once the newest
is bound (combine with `-WhatIf` to preview). Roll Back Driver then has
nothing to go back to; the maker's support page has the older driver.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\use_latest_intel_driver.ps1 -RemoveOlder
```

## Profiling a cell

`scripts\bench_bistro.ps1 -Exe` runs another build of the demo. With the
`trace` build (see `docs/bistro.md`, "Benchmark mode") it writes a Chrome
trace of Bevy's systems and wgpu's calls. Pass
`-Env @{ RUST_LOG = "info,wgpu=info,wgpu_core=info,wgpu_hal=info" }`: Bevy's
default log filter hides wgpu's spans.
