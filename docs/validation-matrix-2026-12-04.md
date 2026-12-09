# Upscaler validation matrix, 2026-12-04

Historical record. The 2026-12-05 baseline in
[perf-baseline-2026-12-05.md](perf-baseline-2026-12-05.md) supersedes these
numbers; this file keeps the 2026-12-04 comparison.

Control conditions: Bistro, fullscreen 1920×1200, camera 1, AO **off**,
frame generation **off**, Quality unless marked Native, 45 s per cell, one
fresh process per cell. Results are the in-app FPS/frame-time counter after
the scene has loaded. Each row is one process; adapters were verified from the
`Renderer adapter` log line.

The XG Mobile connection changes adapter enumeration:

- XG Mobile **on**: AMD RX 6850M XT + Intel Iris Xe are enumerated; the internal
  NVIDIA GPU is not.
- XG Mobile **off**: NVIDIA RTX 3050 Ti + Intel Iris Xe are enumerated; AMD is
  not.

## AMD RX 6850M XT

Driver: Vulkan `26.11.2`; DX12 `32.0.21045.29003`.

| Backend | Off | FSR 3.1 | FSR 4 | XeSS | DLSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| Vulkan | 67.1 FPS / 14.92 ms | **73.9 FPS / 13.53 ms** | n/a | n/a | n/a |
| DX12 | 38.5 FPS / 25.98 ms | 39.0 FPS / 25.61 ms | **41.1 FPS / 24.33 ms** (4.1.2) | 39.5 FPS / 25.33 ms | n/a |

Native AA:

| Backend | Technique | FPS / frame |
| --- | --- | ---: |
| Vulkan | FSR 3.1 Native | 59.9 FPS / 16.70 ms |
| DX12 | FSR 4 Native (4.1.2) | 29.6 FPS / 33.83 ms |

## Intel Iris Xe

Driver: `31.0.101.3962` (the known-good 2022 branch). XeSS is unavailable on
this driver.

| Backend | Off | FSR 3.1 | FSR 4 | XeSS |
| --- | ---: | ---: | ---: | ---: |
| Vulkan | 14.5 FPS / 68.98 ms (windowed reference) | **15.7 FPS / 63.83 ms** (windowed reference) | n/a | n/a |
| DX12 | 4.2 FPS / 237.76 ms | 4.2 FPS / 235.50 ms | **6.7 FPS / 149.38 ms** (3.1.6) | 4.3 FPS / 234.50 ms, FSR 3.1 fallback |

Native AA:

| Backend | Technique | FPS / frame |
| --- | --- | ---: |
| DX12 | FSR 3.1 Native | 4.2 FPS / 238.68 ms |

**Intel Vulkan fullscreen renders correctly** on the laptop display. The
automated `PrintWindow`/desktop capture returns a black image for this
fullscreen Vulkan swapchain, so the two Vulkan numbers above are a captured
**windowed 1920×1200 reference**, not a fullscreen measurement. Read the
fullscreen FPS from the in-app counter. This is a capture limitation, not an
upscaler or fullscreen failure.

## NVIDIA RTX 3050 Ti

Driver: `621.40` (Vulkan), DX12 `32.0.16.2140`.

| Backend | Off | FSR 3.1 | FSR 4 | XeSS | DLSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| Vulkan | 42.9 FPS / 23.33 ms | 46.2 FPS / 21.63 ms | n/a | n/a | **51.7 FPS / 19.32 ms** |
| DX12 | **31.4 FPS / 31.85 ms** | 24.1 FPS / 41.46 ms | 25.4 FPS / 39.40 ms (3.1.6) | 26.6 FPS / 37.59 ms | 23.7 FPS / 42.27 ms |

Native AA:

| Backend | Technique | FPS / frame |
| --- | --- | ---: |
| Vulkan | DLSS Native | 35.4 FPS / 28.22 ms |
| DX12 | DLSS Native | 25.1 FPS / 39.80 ms |

FSR 4 on NVIDIA reports provider **3.1.6**, not 4.1.2; it is the native AMD
fallback. DX12 upscalers are slower than Off at this scene/resolution; the
DX12 path is present/CPU-bound here, so upscaling does not pay off.

## Working matrix

| GPU | Vulkan | DX12 |
| --- | --- | --- |
| AMD RX 6850M XT | FSR 3.1; Off | FSR 3.1; FSR 4.1.2; XeSS; Off |
| Intel Iris Xe (31.x) | FSR 3.1 (fullscreen; capture black, windowed reference); Off | FSR 3.1; FSR 3.1.6 fallback; Off |
| NVIDIA RTX 3050 Ti | DLSS; FSR 3.1; Off | DLSS; FSR 3.1; FSR 3.1.6; XeSS; Off |

Not available by design or driver:

- DLSS on AMD/Intel.
- FSR 4 / XeSS on Vulkan (DX12-only in this integration on 2026-12-04).
  (Superseded for XeSS 2026-12-05: XeSS has a Vulkan path, `docs/xess.md`.
  FSR 4 is still DX12 only.)
- XeSS on Intel driver `31.0.101.3962` (`XESS_RESULT_ERROR_UNSUPPORTED_DRIVER`).
- FSR/DLSS on Intel DX12 driver `32.x` (the `RendererCompatibility` gate; the
  WGSL FSR path TDRs on that driver). Use XeSS/Off there, or set
  `BEVY_RENDER_TARGETS_ALLOW_INTEL_DX12_UPSCALERS=1` to retest.
  (Superseded 2026-12-05: the hang no longer reproduces and the gate is
  opt-in via `BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS`; see
  `perf-baseline-2026-12-05.md`.)

## Notes

- FSR 3.1 is the WGSL port of **3.1.4**; FSR 4 falls back to native **3.1.6**
  on Intel/NVIDIA and runs **4.1.2** on AMD.
- The first NVIDIA block of the matrix was invalid: with the XG Mobile
  connected, `WGPU_ADAPTER_NAME=NVIDIA` silently fell back to AMD because the
  internal NVIDIA GPU was not enumerated. `validate_bistro.ps1` now asserts the
  requested adapter, and the NVIDIA cells were rerun with the XG Mobile off.
- Captures and logs are in `%TEMP%\cortao-runs\matrix-20261204-221909`
  (AMD/Intel) and `matrix-20261204-224115` (NVIDIA).
- Intel Vulkan fullscreen is confirmed working on the laptop display, but
  `PrintWindow`/desktop capture returns black for that swapchain. The Vulkan
  numbers are a windowed 1920×1200 reference; use the in-app FPS counter for
  the fullscreen run.
