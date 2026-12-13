# Bistro performance baseline, 2026-12-05

All numbers come from `scripts/bench_matrix.ps1 -GpuTimings`. The run
settings were:

- Bistro exterior + interior, camera 1, borderless fullscreen 1920x1200 on
  the built-in panel.
- 8 s warm-up, then 10 s measured.
- One fresh process per cell.
- Quality preset for every upscaler.

The machine is an ASUS laptop with an i9-12900H, 16 GB RAM and Windows 11
22631.

| GPU | Driver | Connection | Scene profile |
| --- | --- | --- | --- |
| Intel Iris Xe (96 EU) | 31.0.101.3962 (2022) | drives the panel | `igpu` (automatic) |
| NVIDIA RTX 3050 Ti Laptop | 32.0.16.2140 / 621.40 | Optimus, presents through the Intel GPU | `full` |
| AMD RX 6850M XT (XG Mobile) | n/a | external, presents through the Intel GPU | `full` |

Column notes:

- **GPU ms** is the sum of Bevy's timed passes.
- **Technique ms** is the selected AO or FSR 3.1 pass. DLSS, FSR 4 and XeSS
  run on their own command lists, so their own cost is not in GPU ms.
- **Unavailable** cells render native; the reason is in `bench.jsonl`.

## Current matrix (after the DX12 bindless fix)

FPS, same settings as below, `scripts/bench_matrix.ps1 -GpuTimings`, run after
the Bevy patch in `patches/` (see "DX12 root cause" at the end). AO cells have
the upscaler off; upscaler cells have AO off. "n/a" is unavailable on that
GPU/backend, with the reason in `bench.jsonl`.

| GPU | Backend | Native | VBAO | CORTAO | CACAO | FSR 3.1 | FSR 4 | XeSS | DLSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Iris Xe | Vulkan | 22.3 | 19.2 | 18.1 | 19.8 | 21.5 | n/a | n/a | n/a |
| Iris Xe | DX12 | 16.4 | 15.1 | 14.2 | 15.2 | 16.5 | n/a | n/a | n/a |
| RTX 3050 Ti | Vulkan | 47.8 | 42.6 | 39.9 | 42.9 | 50.4 | n/a | n/a | 50.8 |
| RTX 3050 Ti | DX12 | 40.0 | 36.7 | 34.9 | 37.2 | 43.1 | n/a | 46.9 | 41.4 |
| RX 6850M XT | Vulkan | 74.6 | 64.0 | 67.5 | 67.9 | 75.9 | n/a | n/a | n/a |
| RX 6850M XT | DX12 | 70.1 | 56.7 | 59.4 | 65.5 | 73.1 | 60.1 | 78.3 | n/a |

What changed against the first matrix:

- DX12 roughly doubled: RX 6850M XT 34.6 -> 70.1, RTX 3050 Ti 26.5 -> 40.0,
  Iris Xe 4.8 -> 16.4 FPS. XeSS on the RX 6850M XT went from 37.1 to 78.3.
- Vulkan is unchanged.
- Upscalers now show where the frame is GPU-bound: XeSS is the fastest DX12
  option on both discrete GPUs. FSR 4 on the RX 6850M XT (RDNA2, provider
  4.1.2) costs more than it saves: 60 FPS against 70 native.
- The Iris Xe had no XeSS in this run: the bound driver was 31.0.101.3962.
  With Intel's 32.x bound it does; see the next section.

Raw data: `%TEMP%\cortao-runs\matrix-bindless\bench.jsonl` and `matrix.md`.

### Iris Xe on Intel's driver 32.0.101.7095

Same matrix, Intel cells only, after binding Intel's driver with
`scripts/use_latest_intel_driver.ps1` (the rows above are on the ASUS
31.0.101.3962). The Intel DX12 FSR gate was lifted for this run (see
`docs/support_matrix.md`); no GPU reset (`igfxn` 4101) occurred.

| Driver | Backend | Native | VBAO | CORTAO | CACAO | FSR 3.1 | XeSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 31.0.101.3962 | Vulkan | 22.3 | 19.2 | 18.1 | 19.8 | 21.5 | n/a |
| 32.0.101.7095 | Vulkan | 22.1 | 20.4 | 18.9 | 20.5 | 22.3 | n/a |
| 31.0.101.3962 | DX12 | 16.4 | 15.1 | 14.2 | 15.2 | 16.5 | n/a |
| 32.0.101.7095 | DX12 | 14.9 | 13.9 | 13.0 | 13.9 | 14.8 | 15.6 |

- XeSS now runs on the Iris Xe (XeSS 2.0.2 DP4a, 1130x706 -> 1920x1200) and
  is the fastest DX12 option there, by under 1 FPS.
- DX12 is ~9% slower on 32.x: per frame, 36 ms recording and 29 ms
  `queue.submit` against 25 and 20 ms on 31.x. The frame is CPU/driver-bound,
  so upscalers barely move it. Vulkan is unchanged and still the better
  backend on the Iris Xe.
- VBAO and CORTAO on DX12 have p95 frame times above 100 ms (mean 72-77 ms):
  periodic hitches that Vulkan does not show.

Raw data: `%TEMP%\cortao-runs\matrix-intel32\bench.jsonl` and `matrix.md`;
the hang isolation runs are in `%TEMP%\cortao-runs\intel32\`.

Both DX12 points above (recording and submit time, and the hitches) were
tracked down and fixed later the same day; see the next section.

## Iris Xe on DX12: upload buffers and direct draws (2026-12-05)

Dev build with `WGPU_VALIDATION=0 WGPU_DEBUG=0`, 1920x1200 fullscreen,
Courtyard camera, no upscaler, 15 s after a 10 s warm-up, driver
32.0.101.7095. "Pool" is the `wgpu-hal` upload-buffer patch
(`patches/README.md`); "direct" is the demo's direct drawing on Intel DX12
(`docs/bistro.md`).

| Iris Xe | FPS | p50 | p99 | Record | Submit | GPU total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12, before | 14.87 | | | 34.2 ms | 21.7 ms | 53.5 ms |
| DX12, pool | 15.78 | 65.5 ms | 72.3 ms | 6.5 ms | 5.5 ms | 51.8 ms |
| DX12, pool + direct | 21.06 | 49.4 ms | 52.7 ms | 10.6 ms | 4.4 ms | 42.0 ms |
| DX12, before, VBAO | 14.06 | | | | | 59.1 ms |
| DX12, pool + direct, VBAO | 18.31 | 56.5 ms | 60.7 ms | 10.8 ms | 4.5 ms | 49.1 ms |
| Vulkan | 22.56 | 44.3 ms | 47.5 ms | 3.9 ms | 2.3 ms | 36.9 ms |
| Vulkan, VBAO | 20.10 | | | | | 42.3 ms |

Before the pool the DX12 frame times repeated 66 / 40 / 93 ms, with AO or
without: the earlier "hitches with VBAO/CORTAO" were not the AO.

Per-pass GPU time on the Iris Xe after the pool, indirect draws on both:

| Pass | DX12 | Vulkan |
| --- | ---: | ---: |
| Main opaque | 19.38 ms | 16.71 ms |
| Main transmissive (glass) | 8.01 ms | 1.05 ms |
| Early prepass | 7.26 ms | 5.75 ms |
| Sun shadows | 4.82 ms | 3.96 ms |
| Uniform allocation (compute) | 0.95 ms | 0.13 ms |
| Bin unpacking (compute) | 0.64 ms | 0.05 ms |
| Everything | 51.8 ms | 36.9 ms |

- With transmission off (`BISTRO_NO_TRANSMISSION=1`) the glass moves to the
  opaque pass and costs 0.3 ms there on either API; DX12 went from 15.8 to
  19.2 FPS and Vulkan from 22.6 to 23.5. So it was not the glass shader but
  how the glass is drawn: one indirect draw call a mesh.
- With direct drawing the glass pass takes 1.39 ms on DX12.
- What is left between the two APIs is the opaque pass and the prepass.

RX 6850M XT, same settings:

| RX 6850M XT | FPS | GPU total | Glass pass | SSAO / CACAO |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 71.33 | 8.8 ms | 0.52 ms | |
| DX12, VBAO | 62.16 | 10.6 ms | 0.55 ms | 1.54 ms |
| DX12, CACAO | 64.24 | 10.4 ms | 0.52 ms | 0.91 ms |
| Vulkan, VBAO | 61.62 | 9.0 ms | 0.16 ms | 1.05 ms |
| DX12, direct drawing forced | 71.98 | 7.6 ms | 0.17 ms | |

- VBAO on AMD DX12 is shader time (1.54 ms against 1.05 ms on Vulkan, and
  the opaque pass takes 0.8 ms longer with it). CACAO is cheaper there.
- Forced direct drawing gains 0.35 ms of GPU time on AMD but adds 2.6 ms of
  recording (5.4 -> 8.0 ms), which costs frames once an upscaler lifts the
  frame rate. It stays off outside Intel DX12.

Raw data: `%TEMP%\cortao-runs\dx12prof` (before), `dx12pool`, `dx12notrans`,
`dx12noind`, `dx12final`; traces in `%TEMP%\cortao-runs\trace`.

## Packaged build after the day's fixes (2026-12-05)

`cargo xtask dist` build with the normal maps on, the player's benchmark, the
upload-buffer pool and direct drawing on Intel DX12. 1920x1200 fullscreen,
Courtyard camera, 30 s after an 8 s warm-up (frame generation on DX12: 60 s).
No cell lost the device, and no frame took more than 2.5x the average.

| Cell | Iris Xe DX12 | Iris Xe Vulkan | RX 6850M XT DX12 | RX 6850M XT Vulkan |
| --- | ---: | ---: | ---: | ---: |
| Native, no AO | 21.0 | 22.7 | 71.6 | 75.1 |
| Native, VBAO | 18.1 | | 60.7 | 69.6 |
| XeSS Quality, CACAO | 24.2 | | 69.9 | |
| FSR 4 Quality, CACAO | | | 60.1 | |
| FSR 3.1 Quality + frame generation (rendered) | 13.2 | 13.3 | 57.9 | 59.7 |
| Camera tour, VBAO | 20.5 | | | |

- XeSS on the Iris Xe with DX12 was 15.6 FPS in the driver 32.x matrix above:
  with the CPU out of the way, the lower render resolution now pays.
- With frame generation every rendered frame had a generated one in all four
  cells.

The player's benchmark (`--benchmark`: one tour loop of 51.55 s, VBAO, no
upscaler, 1600x900 window):

| GPU | Average | 1% low |
| --- | ---: | ---: |
| RX 6850M XT, Vulkan | 96.4 FPS | 64.5 FPS |
| Iris Xe, DX12 | 25.4 FPS | 16.6 FPS |
| Apple A18 Pro, Metal (2816x1762, MetalFX Performance) | 22.5 FPS | 18.0 FPS |

Normal maps (on by default since this build) cost nothing measurable: RX
6850M XT on Vulkan 77-90 FPS with and 73-94 without over four cameras (dev
build, within run-to-run noise at each), A18 Pro 20.8 with and 21.2 without.

Apple A18 Pro, `Bistro.app` started through its launcher, 2816x1762: native
20.8, FSR 3.1 13.3, FSR 1 21.3, MetalFX Quality 19.8, Performance 22.5, FSR
3.1 + frame generation 8.1 still and 6.7 on the tour (rendered). All cells
exit by themselves; the same as the earlier Mac runs.

Raw data: `%TEMP%\cortao-runs\final-verify`, `final-player-amd`,
`final-player-intel`; on the Mac `~/cortao-bench/bundle` and `final`.

## Default benchmark on every target (2026-12-06)

The player's benchmark (`--benchmark`) on the packaged build of 2026-12-06,
everything at its default: clouds on, VBAO, rasterised lighting, no upscaler
on Windows (1600x900 window), MetalFX Performance on the Mac (2816x1762).
The launcher's default API is Vulkan on Windows and Metal on the Mac. One run
per cell.

| GPU | API | Average | 1% low |
| --- | --- | ---: | ---: |
| AMD RX 6850M XT (XG Mobile) | Vulkan (default) | 95.7 FPS | 65.9 FPS |
| AMD RX 6850M XT (XG Mobile) | DX12 | 80.8 FPS | 42.8 FPS |
| NVIDIA RTX 3050 Ti Laptop | Vulkan (default) | 57.6 FPS | 32.1 FPS |
| NVIDIA RTX 3050 Ti Laptop | DX12 | 50.9 FPS | 32.9 FPS |
| Intel Iris Xe | Vulkan (default) | 26.2 FPS | 21.6 FPS |
| Intel Iris Xe | DX12 | 24.4 FPS | 18.5 FPS |
| Apple A18 Pro | Metal | 22.9 FPS | 16.6 FPS |

- The RTX 3050 Ti is the laptop's internal GPU and is only there while the XG
  Mobile is off (switched by a script for that laptop, not part of the project). The
  two NVIDIA cells and Iris Xe Vulkan were run in that state; the AMD cell
  and Iris Xe DX12 with the XG Mobile on.
- The test suite (`cargo test --workspace -- --test-threads=1`) passes with
  the RTX 3050 Ti as the adapter, as it does on the RX 6850M XT and the Mac.
- RX 6850M XT on DX12: the run finished with nothing in the game's log, the
  clouds drawn, FSR 4 offered and Solari greyed out (wgpu's DX12 backend
  cannot run it). It is the first run of this benchmark on that cell, so
  there is no earlier number to compare its 1% low with; the slowest frame
  took 27.3 ms.
- Solari on the RTX 3050 Ti with Vulkan: 20.7 FPS average, 12.0 FPS 1% low,
  twice the RX 6850M XT (next section).

Raw data: the benchmark lines are in `%TEMP%\cortao-runs\default-nvidia-vulkan.ps.log`,
`default-nvidia-dx12.ps.log`, `default-intel-vulkan.ps.log`,
`solari-nvidia-vulkan.ps.log`, the test log in `test-nvidia.log`, RX 6850M XT
DX12 in `default-amd-dx12`; the other
cells are those of the next section.

### Second build of 2026-12-06

The same benchmark on the package rebuilt after the render-target policy, the
selector panel, Solari's denoisers and the CORTAO normal fix. Nothing in the
default path was meant to change; one run per cell.

| GPU | API | Average | 1% low | First build |
| --- | --- | ---: | ---: | ---: |
| AMD RX 6850M XT (XG Mobile) | Vulkan (default) | 93.9 FPS | 67.0 FPS | 95.7 / 65.9 |
| AMD RX 6850M XT (XG Mobile) | DX12 | 78.7 FPS | 39.0 FPS | 80.8 / 42.8 |
| NVIDIA RTX 3050 Ti Laptop | Vulkan (default) | 60.5 FPS | 36.7 FPS | 57.6 / 32.1 |
| NVIDIA RTX 3050 Ti Laptop | DX12 | 49.8 FPS | 30.7 FPS | 50.9 / 32.9 |
| Intel Iris Xe | Vulkan (default) | 25.6 FPS | 20.6 FPS | 26.2 / 21.6 |
| Intel Iris Xe | DX12 | 24.2 FPS | 16.6 FPS | 24.4 / 18.5 |
| Apple A18 Pro | Metal | 23.2 FPS | 18.5 FPS | 22.9 / 16.6 |

- Averages are within 3% of the first build except the RTX 3050 Ti on Vulkan
  (5% higher). The 1% lows of the two DX12 cells on AMD and Intel are 9 to
  10% lower in this single run; not repeated.
- The test suite passes on the RX 6850M XT, the RTX 3050 Ti and the Mac; the
  Mac's package is signed.
- CORTAO as the AO on the Mac (Metal), same benchmark: 21.2 FPS, nothing in
  the game's log.

Solari with a denoiser, the same benchmark from the package, one run each:

| GPU | Settings | Average | 1% low | Without a denoiser (first build) |
| --- | --- | ---: | ---: | ---: |
| RX 6850M XT, Vulkan | SVGF, ReSTIR off, FSR 3.1 Quality | 38.5 FPS | 29.0 FPS | 10.1 / 6.8 (ReSTIR on, no upscaler) |
| RTX 3050 Ti, Vulkan | DLSS RR Performance, ReSTIR off | 40.7 FPS | 29.8 FPS | 20.7 / 12.0 (ReSTIR on, no upscaler) |

The settings differ from the first build's rows in more than the denoiser
(ReSTIR, render resolution), so the last column is where Solari stood, not a
like-for-like cost. `docs/solari-denoising.md` has the per-setting numbers.

## Solari (2026-12-06)

The player's benchmark on the packaged build, which now contains Solari
(`bevy_solari`), with the default rasterised lighting and with
`BISTRO_LIGHTING=solari`. One run each.

| GPU | Raster, average | Raster, 1% low | Solari, average | Solari, 1% low |
| --- | ---: | ---: | ---: | ---: |
| RX 6850M XT, Vulkan (1600x900) | 95.7 FPS | 65.9 FPS | 10.1 FPS | 6.8 FPS |
| RTX 3050 Ti, Vulkan (1600x900) | 57.6 FPS | 32.1 FPS | 20.7 FPS | 12.0 FPS |
| Iris Xe, DX12 (1600x900) | 24.4 FPS | 18.5 FPS | cannot run | |
| Apple A18 Pro, Metal (2816x1762, MetalFX Performance) | 22.9 FPS | 16.6 FPS | 3.3 FPS | 2.8 FPS |

- Rasterised, the numbers are those of the day before (Clouds, below):
  having Solari in the build costs nothing while it is off. A first RX 6850M
  XT run, started right after the package build, gave 91.3 / 61.5; the run in
  the table was a few minutes later.
- Solari with ReSTIR, no upscaler on Windows. In a dev build at 1600x900 on
  the RX 6850M XT (one street view, standing still): 9 FPS as benchmarked,
  22 FPS with FSR 3.1 Performance, 23 FPS without ReSTIR; both faster
  settings are visibly noisier.
- Solari does not run on DX12 on either GPU, nor on the Iris Xe with Vulkan.

Raw data: `%TEMP%\cortao-runs\solari-player-amd2`, `solari-player-intel`,
`solari-player-amd-rt`, `solari1` to `solari4`; on the Mac
`~/Pictures/Bistro/benchmark.jsonl` (last two lines) and
`~/cortao-bench/simple.log`, `solari.log`.

### Third build of 2026-12-06: CORTAO's cost

The package rebuilt after the CORTAO work (half-resolution tracing, one
mip-chain texture, slope compensation 2 in the demo). The default benchmark
uses Bevy VBAO, so its cells show that nothing else moved; the CORTAO column
is the same benchmark with `BISTRO_AO=cortao`. One run per cell.

| GPU | API | Average | 1% low | Second build | With CORTAO |
| --- | --- | ---: | ---: | ---: | ---: |
| AMD RX 6850M XT (XG Mobile) | Vulkan (default) | 96.0 FPS | 70.1 FPS | 93.9 / 67.0 | 94.9 / 64.6 |
| AMD RX 6850M XT (XG Mobile) | DX12 | 81.9 FPS | 43.5 FPS | 78.7 / 39.0 | |
| NVIDIA RTX 3050 Ti Laptop | Vulkan (default) | 63.9 FPS | 38.7 FPS | 60.5 / 36.7 | 63.2 / 39.1 |
| NVIDIA RTX 3050 Ti Laptop | DX12 | 50.8 FPS | 33.4 FPS | 49.8 / 30.7 | |
| Intel Iris Xe | Vulkan (default) | 26.4 FPS | 21.9 FPS | 25.6 / 20.6 | 26.1 / 21.1 |
| Intel Iris Xe | DX12 | 24.9 FPS | 19.1 FPS | 24.2 / 16.6 | |
| Apple A18 Pro | Metal | 23.1 FPS | 17.7 FPS | 23.2 / 18.5 | 22.9 / 17.1 |

- With CORTAO the benchmark is within 1 to 2% of the default on every GPU.
  On the A18 Pro it was 21.2 FPS with a 1% low of 10.0 in the second build.
- The test suite passes on the RX 6850M XT, the RTX 3050 Ti and the Mac; the
  Mac's package is signed.

GPU time of each AO technique, development build, Terrace camera, 1600x900,
Vulkan (`BISTRO_GPU_TIMINGS=1`):

| GPU | CORTAO before | CORTAO, full resolution | CORTAO, half (demo default) | Bevy VBAO | CACAO |
| --- | ---: | ---: | ---: | ---: | ---: |
| Intel Iris Xe | 5.95 ms | 5.63 ms | 2.33 ms | 3.45 ms | 2.74 ms |
| AMD RX 6850M XT | 0.66 ms | 0.73 ms | 0.30 ms | 0.45 ms | 0.58 ms |

- Half resolution: the main pass traces one pixel in four, and the filter's
  five taps rebuild the full-resolution buffer guided by the full-resolution
  depth and normals. Picture brightness against full resolution, under TAA:
  0.999 to 1.002 in the regions measured.
- One texture with a mip chain in place of eight textures behind a `switch`:
  4% on the Iris Xe. The sampling spiral as a table instead of `pow`, `cos`,
  `sin` and `log2` per sample: 1%.
- Accuracy against ray-traced occlusion is in the README ("Measured against
  ray-traced occlusion"). The reference pass ran on the RX 6850M XT and the
  RTX 3050 Ti (Vulkan).

### Fourth build of 2026-12-06: translucent leaves

The package rebuilt after the first round of the scene fidelity pass: leaves,
plants and curtains let light through (diffuse transmission 0.6), and unlit
lamp glass is white. Translucency is on by default and is the only change
that costs time: every light is worked out a second time for the far side of
those surfaces. One run per cell; run-to-run differences between the second
and third build were 2 to 4%.

| GPU | API | Average | 1% low | Third build |
| --- | --- | ---: | ---: | ---: |
| AMD RX 6850M XT (XG Mobile) | Vulkan (default) | 89.8 FPS | 61.8 FPS | 96.0 / 70.1 |
| AMD RX 6850M XT (XG Mobile) | DX12 | 76.3 FPS | 38.7 FPS | 81.9 / 43.5 |
| NVIDIA RTX 3050 Ti Laptop | Vulkan (default) | 59.3 FPS | 30.8 FPS | 63.9 / 38.7 |
| Intel Iris Xe | Vulkan (default) | 25.2 FPS | 19.4 FPS | 26.4 / 21.9 |
| Apple A18 Pro | Metal | 22.9 FPS | 18.0 FPS | 23.1 / 17.7 |

### Fifth build of 2026-12-06: CORTAO by default, glass, auto exposure

CORTAO is the default AO (it was Bevy VBAO), and the second round of the
fidelity pass is in: one screen-space transmission step for glass, auto
exposure, reflection probes in the dining room, the sun's contact shadows in
the full scene-detail profile, bloom 0.04. One run per cell.

| GPU | API | Average | 1% low | CORTAO default alone |
| --- | --- | ---: | ---: | ---: |
| AMD RX 6850M XT (XG Mobile) | Vulkan (default) | 84.5 FPS | 56.1 FPS | 91.8 / 61.9 |
| AMD RX 6850M XT (XG Mobile) | DX12 | 81.4 FPS | 38.9 FPS | not run |
| NVIDIA RTX 3050 Ti Laptop | Vulkan (default) | 57.6 FPS | 28.3 FPS | not run (fourth build, VBAO: 59.3 / 30.8) |
| Intel Iris Xe | Vulkan (default) | 23.5 FPS | 18.2 FPS | not run |
| Apple A18 Pro | Metal | 21.6 FPS | 15.0 FPS | 23.0 / 17.2 |

- On the Iris Xe, one run each with one item off: no contact shadows 24.2
  FPS against 22.7 with them (so the integrated-GPU profile has none), no
  auto exposure 24.1, no transmission step 23.1.
- Two changes came after the AMD, Intel and Apple runs and are only in the
  RTX 3050 Ti row, which was run on the released build
  (`Bistro-0.1.0-windows-x64.zip`): window glass reflects less, and the
  lamps are off by day (fewer lights in the daytime benchmark). The test
  suite passes on the RTX 3050 Ti with that build.

About 5 to 7% of the average on the three Windows GPUs, nothing measurable on
the A18 Pro. In a view that foliage fills (Terrace, 1600x900) the row itself
measures 97.4 -> 89.4 FPS on the RX 6850M XT and 25.6 -> 23.8 FPS on the Iris
Xe. The panel's **Translucency** row and `BISTRO_TRANSLUCENCY=0` give the
time back.

### Sixth build of 2026-12-06: street cubemap, cloud shade, HBAO, no vsync in the benchmark

In since the fifth build: the street's cubemap (reflections outdoors), clouds
that dim the sun, the dining room without its second copy of the building,
HBAO as a fourth AO technique, and the MetalFX denoiser. The benchmark now
presents without vsync on every API (the line's `present` field), so these
rows are not comparable with the vsync rows above on DX12. One run per cell,
the player's benchmark, everything at its default (CORTAO).

| GPU | API | Average | 1% low | With HBAO |
| --- | --- | ---: | ---: | ---: |
| AMD RX 6850M XT (XG Mobile) | Vulkan (default) | 83.7 FPS | 36.2 FPS | not run |
| AMD RX 6850M XT (XG Mobile) | DX12 | 89.0 FPS | 37.4 FPS | 89.1 / 37.6 |
| NVIDIA RTX 3050 Ti Laptop | Vulkan (default) | 55.7 FPS | 26.4 FPS | 55.5 / 25.7 |
| NVIDIA RTX 3050 Ti Laptop | DX12 | 45.9 FPS | 23.0 FPS | not run |
| Intel Iris Xe | Vulkan (default) | 21.8 FPS | 13.2 FPS | 22.2 / 13.3 |
| Intel Iris Xe | DX12 | 20.1 FPS | 9.0 FPS | not run |
| Apple A18 Pro | Metal | 20.4 FPS | 7.2 FPS | still view: 20.1 (CORTAO 19.8) |

- **The 1% low is the street's cubemap.** The tour runs through dusk, where
  the cubemap is retaken every two seconds, a face at a time, and a face
  costs its frame about as much again. RX 6850M XT on Vulkan with
  `BISTRO_STREET_PROBE=0`: 89.4 FPS and 63.8 FPS 1% low, against 83.7 and
  36.2 with it. With a steady light (a still view, the day cycle off) it
  costs nothing.
- **DX12 against Vulkan without vsync.** On the RX 6850M XT DX12 is ahead
  (89.0 against 83.7). On the RTX 3050 Ti it is 18% behind (45.9 against
  55.7), and on the Iris Xe 8% (20.1 against 21.8). What the two APIs differ
  in is the CPU time to record a frame: 4.6 against 1.7 ms on the RX 6850M
  XT's runs, 8.0 against 2.6 ms on the RTX 3050 Ti's (`cpu_phases.record_ms`;
  the same CPU, the second pair on the laptop's own GPU path).
- Earlier the same day, the build before these changes on the RX 6850M XT,
  with and without vsync: DX12 83.1 FPS (1% low 46.6) with, 99.8 (68.2)
  without, 84.4 (47.8) with `Mailbox`; Vulkan 89.6 (63.6), 89.7 (62.0) and
  84.8 (54.2).
- HBAO costs the benchmark nothing measurable against CORTAO on any of the
  four GPUs.

Solari on the camera tour (fly-through), ReSTIR off and on:

| GPU | Denoiser | Upscaling | ReSTIR off | ReSTIR on |
| --- | --- | --- | ---: | ---: |
| RX 6850M XT, Vulkan, 1600x900 (dev build) | SVGF | FSR 3.1 Quality | 39.8 FPS, 1% low 28.0 | 19.4 FPS, 1% low 14.4 |
| RTX 3050 Ti, Vulkan, 1600x900 | DLSS RR | its own, Performance | 40.9 FPS, 1% low 26.2 | 38.1 FPS, 1% low 24.9 |
| A18 Pro, Metal, 2816x1762 | MetalFX Denoiser | its own, Performance | 12.0 FPS, 1% low 8.8 | 11.2 FPS, 1% low 8.7 |
| A18 Pro, Metal, 2816x1762 | SVGF | MetalFX Performance | 12.7 FPS, 1% low 7.5 | not run |

Tests with this build: the workspace's suite passes on the RX 6850M XT and
the RTX 3050 Ti (14 of 14 test binaries each) and on the A18 Pro (11 of 11);
it was not run on the Iris Xe this round.

## Clouds (2026-12-06)

The player's benchmark on the packaged build with the clouds on (their
default), against the same benchmark the day before without them:

| GPU | Average | 1% low | Before, average | Before, 1% low |
| --- | ---: | ---: | ---: | ---: |
| RX 6850M XT, Vulkan | 95.1 FPS | 67.8 FPS | 96.4 | 64.5 |
| Iris Xe, DX12 | 24.4 FPS | 18.5 FPS | 25.4 | 16.6 |
| Apple A18 Pro, Metal (2816x1762, MetalFX Performance) | 23.1 FPS | 18.2 FPS | 22.5 | 18.0 |

The tour is mostly street level, where little sky is in view. What the clouds
cost depends on how much sky is: dev build, 1920x1200 fullscreen, no
upscaler, no AO, vsync off, 15 s after a 10 s warm-up.

| View | Clouds | RX 6850M XT Vulkan | Iris Xe Vulkan | Iris Xe DX12 | A18 Pro (2816x1762, packaged) |
| --- | --- | ---: | ---: | ---: | ---: |
| Courtyard (little sky) | off | 72.2 | 22.4 | 21.3 | 20.2 |
| Courtyard | on | 71.9 | 22.4 | 21.3 | 19.3 |
| Rooftop (sky in most of the picture) | off | 135.5 | 51.1 | 47.3 | 40.4 |
| Rooftop | on | 111.6 | 42.7 | 39.1 | 29.5 |

- The cloud pass (Bevy's transparent pass) takes 1.6-1.9 ms on the RX 6850M
  XT with 28 steps and 3.5-3.9 ms on the Iris Xe with 16.
- The A18 Pro shades 2.2 times the pixels of the other two, which is why the
  rooftop view costs it most; with MetalFX Performance the clouds are marched
  at half the resolution.
- The Mac column was measured one shader revision earlier than the others
  (before a texture lookup per light sample was removed).

Raw data: `%TEMP%\cortao-runs\cloudcost2`, `clouds-player-amd`,
`clouds-player-intel`; on the Mac `~/cortao-bench/clouds`.

## XeSS on Vulkan (2026-12-05)

XeSS Quality now also runs on Vulkan (Windows; Intel ships no runtime for
other systems). Same bench, 1920x1200, AO off, static camera, both cells in
one session:

| GPU | Vulkan native | XeSS Vulkan | XeSS DX12 (matrix above) |
| --- | ---: | ---: | ---: |
| Iris Xe (driver 32.0.101.7095) | 23.1 | **27.4** | 15.6 |
| RX 6850M XT | 76.7 | **80.0** | 78.3 |

- XeSS on Vulkan is the fastest option on both GPUs, and on the Iris Xe the
  first upscaler that pays for itself (+19%).
- `xessGetVersion` reports 2.0.2 for the 3.0.2 SDK's runtime; the line
  records it as `xess_version`.
- Edges are clean with no doubling in the crops; thin wires reconstruct
  better than native. Moving-camera checks: see the `pan`, `cut` and `tour`
  motion modes in `docs/bistro.md`.

Raw data: `%TEMP%\cortao-runs\xess-vk\bench.jsonl` and the PNGs next to it.

## Motion, cuts and UI under frame generation (2026-12-05)

The last item on the final upscaler list, now verified on Intel too.

**Iris Xe, Vulkan, 1600x900, AO off, Quality**, one tour loop (51.55 s) per
upscaler, 24 shots each:

| Cell | FPS | p99 ms |
| --- | ---: | ---: |
| Native (TAA) | 30.0 | 49.6 |
| XeSS | 33.9 | 67.0 |
| FSR 3.1 | 29.1 | 52.4 |
| FSR 1 | **34.8** | 57.4 |

- **No ghosting:** shot by shot against native, the mean difference is
  1-8/255. The larger values hit every upscaler at the same shots, and
  the crops show those frames shifted sideways (the shot lands a frame
  earlier or later). Edges are clean, with no trails behind lanterns or
  awnings.
- **Camera cuts:** the reset differs from no reset by 1.2/255 (XeSS) and
  1.7/255 (FSR 3.1). That matches the RX 6850M XT's 2/255.
- **Tour FPS:** XeSS and FSR 1 both pay off on the Iris Xe in motion
  (+13% and +16%); FSR 3.1 does not.

**UI under frame generation:** FSR 3.1 x2 on the RX 6850M XT (Vulkan), during
the tour, with `BISTRO_FRAMEGEN_DEBUG=only-generated`, so every presented
frame is a generated one. The desktop was captured four times per run.

- Frame generation ran the whole loop: 3047 generated for 3047 rendered.
- `protect_ui` on (the default): the stats HUD and settings panel are crisp
  in every capture, including the FPS numbers that change every frame.
- `protect_ui` off: both panels smear and double while the camera moves,
  which shows the check catches the problem.

Raw data: `%TEMP%\cortao-runs\intel-motion\` and
`%TEMP%\cortao-runs\fg-ui\`.

## Frame generation on DX12 after the command-allocator fix (2026-12-05)

`dist` build, 1920x1200, AO off, FSR 3.1 Quality, frame generation x2 where
listed. Still = camera 1; tour = the 24-shot street tour. Before the fix
(`patches/README.md`) AMD DX12 frame generation lost the device within
6-10 s, so it had no number.

| GPU | Backend | Cell | Rendered FPS | p99 ms | Generated / rendered |
| --- | --- | --- | ---: | ---: | --- |
| RX 6850M XT | DX12 | still, 120 s, frame generation | 40.9 | 27.3 | 4911 / 4911 |
| RX 6850M XT | DX12 | tour, frame generation | 45.9 | 26.0 | 2365 / 2365 |
| RX 6850M XT | DX12 | still, no frame generation | 78.9 | 17.9 | - |
| RX 6850M XT | Vulkan | still, frame generation | 55.5 | 19.1 | 1665 / 1665 |
| Iris Xe | DX12 | still, frame generation | 11.2 | 143.3 | 673 / 673 |
| Iris Xe | DX12 | still, no frame generation | 17.2 | 87.0 | - |

- Kernel non-paged pool stayed at ~784 MB through both AMD DX12
  frame-generation runs (it climbed until the reset before).
- Iris Xe DX12 with frame generation: 10.4/10.5 FPS (p99 254 ms) before the
  fix, 11.2 now: its pooled allocators no longer grow either. A first version
  of the fix that created an allocator per big recording dropped it to 6.4.
- Frame generation cost more on DX12 than on Vulkan on the RX 6850M XT
  (40.9 against 55.5 rendered FPS). That was the presenting thread; see
  "Frame generation pacing fix" above (60 FPS rendered on both since).
- Mac regression after the change (A18 Pro, dist build, still, 15 s): native
  21.08, FSR 3.1 13.47, FSR 1 22.04, MetalFX Quality 19.82, Performance
  23.41 FPS, matching the earlier runs; 61/61 `bevy_upscalers` tests pass.
  FSR frame generation crashed on macOS then (never run there before); fixed
  the same day (see "Frame generation pacing fix").

## Frame generation pacing fix (2026-12-05)

Frame generation stuttered and cost far more than its own work. Timing the
presenting thread showed why (dev build, RX 6850M XT, DX12, still camera):

- The copy of the generated frame to the screen waited 13.2 ms on the GPU (a
  whole frame): it was submitted after the render thread had queued the next
  frame, and there is one queue. On Vulkan it waited 0.8 ms; that is a race.
- The thread waited for that copy before it copied the rendered frame and gave
  its slot back, so rendering and presenting took turns.
- On the Iris Xe the pacer took every gap over 100 ms for a hitch and started
  over. With 85-120 ms frames it never had an average, so the rendered frame
  went out right after the generated one: gaps of 8 and 77 ms.

Fixed in `present/thread.rs`, `present/mod.rs` and `present/pacing.rs` (see
`remaining-work.md`, Fixed). `dist` build, 1920x1200, AO off, FSR 3.1 Quality,
frame generation x2, v-sync (120 Hz panel); "alternation" is the share of
consecutive frame times that differ by more than 40% of the median:

| GPU | Backend | Cell | Rendered FPS before | Rendered FPS now | p99 ms | Alternation |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| RX 6850M XT | DX12 | still, 60 s | 40.9 | 60.0 | 17.5 | 0.00 |
| RX 6850M XT | DX12 | tour | 45.9 | 60.0 | 17.5 | 0.00 |
| RX 6850M XT | Vulkan | still | 55.5 | 60.0 | 17.4 | 0.00 |
| Iris Xe | DX12 | still, 60 s | 11.2 (48/130 ms alternating) | 11.2 | 94.4 | 0.00 |
| Iris Xe | Vulkan | still, 60 s | device lost | 13.4 | 101.4 | 0.06 |

- The RX 6850M XT now presents 120 frames a second, 8.4 ms apart, the
  panel's refresh; it renders 60 because v-sync caps it there.
- Without frame generation (same run): RX 6850M XT DX12 77.5, Vulkan 78.0;
  Iris Xe DX12 17.0 FPS. DX12 without frame generation alternates between
  one and two refreshes (0.88): v-sync at ~78 FPS on a 120 Hz panel, the
  same with every upscaler and with none. It is not specific to FSR 3.1.
- Every cell saves its screenshot again; with frame generation it was skipped
  before (`patches/README.md`, `bevy_render` screenshots).
- Apple A18 Pro (Metal, `dist`, 2816x1762), frame generation now runs (it
  crashed, then hung on exit): 6.47 FPS rendered still (p99 169 ms), 6.5 on
  the tour, every frame with a generated one, both exit cleanly. FSR 3.1 alone
  is 13.2 FPS there, so frame generation does not pay off on that GPU. The
  other Mac cells match earlier runs: native 21.1, FSR 1 22.2, MetalFX Quality
  20.4, Performance 23.5 FPS.

## MetalFX (2026-12-05)

Apple's MetalFX temporal scaler now runs in `bevy_upscalers` (`metalfx.rs`).
It ships with macOS, so there is nothing to install. It records into a Metal
command buffer of its own, in frame order. Auto-exposure is on, because the
input is scene-linear HDR; without it MetalFX clips at 2047.

Bench: Apple A18 Pro, Metal, 2816x1762, AO off, static camera 1, 10 s warm-up,
15 s measured, all cells in one session:

| Cell | FPS | p99 ms |
| --- | ---: | ---: |
| Native | 21.1 | 54.4 |
| FSR 1 Quality | 22.0 | 56.5 |
| MetalFX Quality | 20.6 | 54.0 |
| **MetalFX Performance** | **23.5** | 53.6 |
| MetalFX Quality, camera tour (51.55 s) | 21.2 | 90.3 |

- **Performance:** MetalFX Performance is +11% over native. Quality roughly
  breaks even: the scaler costs about what rendering at 1.5x lower
  resolution saves on this 5-core GPU.
- **Detail:** MetalFX rebuilds the thin string-light wires as clean single
  lines, which native and FSR 1 lose. Performance looks as sharp as Quality
  in the crops.
- **Motion:** over the tour, frames match FSR 1's framing with no smearing or
  ghosting.
- **Jitter and motion conventions:** the same as FSR and XeSS. With the
  jitter sign flipped, thin lines come out doubled, which is how the sign
  was settled.
- **Bright-light hue:** where a very bright light meets dark metal (lantern
  frames), MetalFX's edge blending turns the orange glow slightly yellow.
  Flat bright areas keep their level and hue (unit test with 4000/1500/600).
  Working around it would cost two more full-screen passes, so it is left
  as is.

Raw data: `%TEMP%\cortao-runs\mac-metalfx\` (bench.jsonl, stills and 24
tour shots).

## FSR 1 (2026-12-05)

FSR 1 is the cheap option on the final upscaler list. It runs as three WGSL
compute passes in `bevy_upscalers` (MIT, no vendor runtime, every backend):

1. A small TAA at render resolution: YCoCg variance clipping, the
   nearest-depth motion vector, and a Catmull-Rom history fetch. It resets on
   camera cuts.
2. EASU, which upscales to the output size.
3. RCAS, which sharpens; the sharpness slider drives it.

Bench: AO off, static camera 1, one process per cell, 10 s warm-up, 15 s
measured.

Windows, Vulkan, 1600x900:

| GPU | Native | FSR 3.1 Q | XeSS Q | FSR 1 Q | FSR 1 Perf |
| --- | ---: | ---: | ---: | ---: | ---: |
| Iris Xe (driver 32.0.101.7095) | 26.8 | 26.2 | 31.1 | **31.5** | 34.2 |
| RX 6850M XT | 77.1 | 78.4 | 81.1 | **85.6** | 92.5 |

Windows, DX12, 1600x900 (FPS, p99 ms in brackets):

| GPU | Native | FSR 1 Q | FSR 1 Perf |
| --- | ---: | ---: | ---: |
| Iris Xe (driver 32.0.101.7095) | 18.2 (90) | 19.3 (55) | 19.6 (55) |
| RX 6850M XT | 80.0 (18) | 77.7 (21) | 77.3 (26) |

DX12 renders FSR 1 correctly on both GPUs, but it gains little.
- Iris Xe: the main gain is p99, since Intel DX12's periodic hitches shrink.
- RX 6850M XT: FSR 1 comes out 3% slower than native, and a lower render
  resolution does not help (Performance matches Quality). That suggests DX12
  on this GPU is limited by something other than shading, such as
  presentation through the Intel GPU. Vulkan stays the recommendation.

Apple A18 Pro, Metal, 2816x1762:

| Cell | FPS | p99 ms |
| --- | ---: | ---: |
| Native | 19.9 | 96.8 |
| FSR 3.1 Quality | 13.3 | n/a |
| FSR 1 Quality | **21.1** | 55.7 |
| FSR 1 Performance | 24.5 | n/a |
| FSR 1 Quality, camera tour | 22.5 | n/a |

- On Vulkan and Metal, FSR 1 is the fastest upscaler on every GPU here, and the only one that
  pays for itself on the A18 Pro. There it is about +6% at Quality and +23%
  at Performance, and p99 drops from 97 to 56 ms.
- On the Iris Xe, Quality is on par with XeSS (31.5 against 31.1 FPS).
  XeSS looks better, so it stays the Intel recommendation.
- Image: at Quality, FSR 1 looks like native TAA in the crops, with no
  ringing, halos or ghosting. Performance is visibly softer. Like native,
  it misses the thin string-light wires; XeSS and FSR 3.1 reconstruct them
  from their history.
- No frame generation (FSR 1 has none).

Raw data: `%TEMP%\cortao-runs\fsr1\` (Windows Vulkan),
`%TEMP%\cortao-runs\fsr1-dx12\` (Windows DX12) and
`%TEMP%\cortao-runs\mac-fsr1\` (Mac), with the screenshots.

## Apple Silicon (MacBook Neo, A18 Pro)

First Mac run, same demo source built on the Mac (`cargo build --release -p
bistro_demo`, default features). The machine is a MacBook Neo with an Apple
A18 Pro (6 CPU cores, 5-core GPU), 8 GB and macOS 27.0.1. Metal is the only
backend.

- Fullscreen at the panel's native 2816x1762, camera 1, 10 s warm-up, 15 s
  measured, one process per cell, Quality preset.
- The `igpu` scene profile was picked automatically.
- Bindless materials are on (slab 64).
- No GPU timings: Apple GPUs have no timestamp queries inside passes.

| GPU | Backend | Native | VBAO | CORTAO | CACAO | FSR 3.1 | FSR 4 | XeSS | DLSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Apple A18 Pro | Metal | 21.2 | 15.9 | 13.2 | 15.4 | 13.5 | n/a | n/a | n/a |

- A second run an hour earlier agreed within 1 FPS on every cell (20.3, 15.5,
  13.4, 15.2, 13.3).
- The frame is GPU-bound: the CPU records and submits in about 13 ms, then
  waits 32 ms (native) to 70 ms (CORTAO) for the next swapchain image.
- AO costs relatively more than on the Iris Xe: VBAO -25%, CACAO -27%,
  CORTAO -38% (Iris Xe Vulkan: -14%, -11%, -19%).
- FSR 3.1 Quality is slower than native here (13.5 against 21.2 FPS). The
  WGSL FSR passes at 2816x1762 output cost more on this 5-core GPU than the
  lower render resolution saves. (MetalFX, added later the same day, is
  the Mac upscaler: see the MetalFX section above.)
- p95 frame times sit 30-45% above the mean with any AO or FSR, but there is
  no hitching pattern like Intel DX12.
- Each run saved an in-engine screenshot (`BISTRO_BENCH_SCREENSHOT`). All
  five frames render correctly, with the AO and FSR 3.1 active as selected.
- The same machine ran the launcher end to end: a saved "don't ask again" pick
  started the game on the A18 Pro under Metal (see
  `crates/bevy_render_launcher`).

Raw data: `%TEMP%\cortao-runs\mac\bench.jsonl` and the five PNGs; on the Mac,
`~/cortao-bench/`.

Camera tour on the same Mac (one 51.6 s loop, 3 fast days, 2816x1762,
upscaler off):

| AO | FPS | p99 ms |
| --- | ---: | ---: |
| Off | 22.8 | 58.7 |
| VBAO | 16.5 | 95.5 |

The 24 screenshots along the loop match the Windows run: same path, lamps
off by day, glow then point lights at dusk, three nights. Raw data:
`%TEMP%\cortao-runs\mac-tour\`.

## First matrix (before the DX12 fix)

| GPU | Backend | Cell | FPS | Frame ms | p99 ms | GPU ms | Main pass ms | Technique ms |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Iris Xe | Vulkan | native, AO off | 21.3 | 46.9 | 52.2 | 38.8 | 19.0 | |
| Iris Xe | Vulkan | VBAO | 19.2 | 52.2 | | 44.6 | 19.9 | 5.5 |
| Iris Xe | Vulkan | CORTAO | 17.2 | 58.0 | | 49.6 | 20.4 | 9.2 |
| Iris Xe | Vulkan | CACAO | 18.9 | 53.0 | | 44.9 | 20.4 | 4.6 |
| Iris Xe | Vulkan | FSR 3.1 Quality | 21.1 | 47.4 | | 39.2 | 10.7 | 12.5 |
| Iris Xe | Vulkan | FSR 4 / XeSS / DLSS | n/a | n/a | | | | unavailable: DX12 only / not NVIDIA |
| Iris Xe | DX12 | native, AO off | 4.8 | 208.6 | 312 | 71.7 | 24.3 | |
| Iris Xe | DX12 | VBAO / CORTAO / CACAO | 4.6 to 4.7 | ~215 | | 67 to 81 | | |
| Iris Xe | DX12 | FSR 3.1 Quality | 4.7 | 212.1 | | 61.3 | 17.0 | |
| Iris Xe | DX12 | FSR 4 | n/a | n/a | | | | unavailable: AMD runtime offers only FSR 3.1.6 |
| Iris Xe | DX12 | XeSS | n/a | n/a | | | | unavailable: `XESS_RESULT_ERROR_UNSUPPORTED_DRIVER` |
| RTX 3050 Ti | Vulkan | native, AO off | 45.9 | 21.8 | 26.6 | 16.5 | 8.7 | |
| RTX 3050 Ti | Vulkan | VBAO | 43.7 | 22.9 | 37.9 | 17.7 | 8.4 | 1.7 |
| RTX 3050 Ti | Vulkan | CORTAO | 40.1 | 24.9 | 42.3 | 19.4 | 8.5 | 3.4 |
| RTX 3050 Ti | Vulkan | CACAO | 43.5 | 23.0 | 38.7 | 18.0 | 8.5 | 2.0 |
| RTX 3050 Ti | Vulkan | FSR 3.1 Quality | 50.9 | 19.7 | 33.5 | 14.2 | 4.6 | 3.3 |
| RTX 3050 Ti | Vulkan | DLSS Quality | 51.0 | 19.6 | 31.9 | 11.5 | 4.8 | (own list) |
| RTX 3050 Ti | DX12 | native, AO off | 26.5 | 37.7 | 43.2 | 21.2 | 8.2 | |
| RTX 3050 Ti | DX12 | VBAO | 26.3 | 38.0 | 50.3 | 23.1 | 8.0 | 1.7 |
| RTX 3050 Ti | DX12 | CORTAO | 25.1 | 39.8 | 51.0 | 24.1 | 7.9 | 2.9 |
| RTX 3050 Ti | DX12 | CACAO | 25.1 | 39.8 | 49.0 | 22.3 | 7.8 | 1.4 |
| RTX 3050 Ti | DX12 | FSR 3.1 Quality | 24.5 | 40.8 | 47.8 | 19.2 | 4.5 | 3.1 |
| RTX 3050 Ti | DX12 | XeSS Quality | 25.1 | 39.8 | 44.2 | 14.9 | 3.8 | (own list) |
| RTX 3050 Ti | DX12 | DLSS Quality | 25.3 | 39.6 | 42.3 | 16.2 | 4.5 | (own list) |
| RTX 3050 Ti | DX12 | FSR 4 | n/a | n/a | | | | unavailable: AMD runtime offers only FSR 3.1.6 |
| RX 6850M XT | Vulkan | native, AO off | 75.2 | 13.3 | 13.9 | 7.0 | 4.0 | |
| RX 6850M XT | Vulkan | VBAO | 68.5 | 14.6 | 20.2 | 8.1 | 4.3 | 0.7 |
| RX 6850M XT | Vulkan | CORTAO | 67.2 | 14.9 | 16.1 | 8.4 | 4.3 | 1.0 |
| RX 6850M XT | Vulkan | CACAO | 68.3 | 14.6 | 17.3 | 8.2 | 4.2 | 0.9 |
| RX 6850M XT | Vulkan | FSR 3.1 Quality | 73.8 | 13.6 | 17.0 | 6.7 | 2.6 | 1.4 |
| RX 6850M XT | DX12 | native, AO off | 34.6 | 28.9 | 38.0 | 11.2 | 3.7 | |
| RX 6850M XT | DX12 | VBAO / CORTAO / CACAO | 36.4 to 36.7 | ~27.4 | | 12.2 to 12.5 | 3.9 | 0.7 / 1.0 / 0.9 |
| RX 6850M XT | DX12 | FSR 3.1 Quality | 36.7 | 27.3 | 32.2 | 11.0 | 2.4 | 1.4 |
| RX 6850M XT | DX12 | FSR 4 Quality (4.1.2) | 35.9 | 27.9 | 31.6 | 9.7 | 2.4 | (own list) |
| RX 6850M XT | DX12 | XeSS Quality | 37.1 | 27.0 | 30.8 | 9.1 | 2.1 | (own list) |

Raw data:

- `%TEMP%\cortao-runs\matrix-intel\bench.jsonl`
- `matrix-intel-spans\bench.jsonl` (Intel AO and FSR spans)
- `matrix-nv-amd\bench.jsonl`

## Why upscalers barely move the frame rate on the validation laptop

Every upscaler that runs cuts the main pass roughly in half on every GPU,
and its output matches native (XeSS verified visually on NVIDIA DX12).
Frame rate still barely moves, because on the validation machines the frame is not
bound by GPU rendering work. The bench's `cpu_phases` show where the time
goes:

| Cell | Frame ms | GPU ms | Acquire wait | Render-graph record | Queue submit | Present |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| RX 6850M XT Vulkan | 13.3 | 7.0 | 8.0 | 1.8 | 1.6 | 0.4 |
| RX 6850M XT DX12 | 26.7 | 11.3 | 0.2 | 17.8 | 6.1 | 0.6 |
| Iris Xe Vulkan | 46.0 | 38.0 | 35.7 | 4.6 | 3.5 | 0.4 |
| Iris Xe DX12 | 215.7 | 73.8 | 0.1 | 121.3 | 88.0 | 2.5 |

What the phases show:

- **Vulkan on a discrete GPU.** The frame waits for the swapchain image,
  about 8 ms on AMD, even though the GPU is done after 7 ms. Both discrete
  GPUs present to the laptop panel through the Intel GPU, a cross-adapter
  copy plus composition. That caps the RX 6850M XT at about 75 FPS whatever
  the render resolution. The vsync, immediate and mailbox present modes all
  measure the same.
- **DX12 on any GPU.** The time goes into the render graph and its queue
  submits inside wgpu's DX12 backend: 24 ms per frame on AMD and 210 ms on
  Intel, against about 3 to 8 ms on Vulkan. Present itself is cheap. The
  following were tried and ruled out:
  - the frame-latency waitable object,
  - the DComp presentation system,
  - all present modes,
  - wgpu's indirect-call validation,
  - FXC instead of DXC (much worse),
  - GPU preprocessing (fully supported).

  The cause was later found with a trace of wgpu's own calls (see
  "DX12 root cause" below).
- **Iris Xe Vulkan** is genuinely GPU-bound: the 3D engine is at ~100%.
  There, FSR 3.1's own 12.5 ms equals what it saves, so it breaks even.

**Use Vulkan** on every GPU in the validation machines (as measured before the DX12 fix below; after it, AMD DX12 is within 7% of Vulkan). Expect upscaler FPS gains only
where rendering is the bottleneck: an external monitor on the XG Mobile, a
higher resolution, or heavier AO and lighting.

## Iris Xe tuning (Vulkan)

Before this work the Iris Xe ran the scene at 4 to 12 FPS. Two fixes raised
it, measured on Vulkan, AO off, 1920x1200:

1. **Texture mips** (`bistro_texprep`): ~14.5 to 16.0 FPS. The source KTX2
   files had no mip chain.
2. **Automatic `igpu` profile**: 16.3 to 21.3 to 22.3 FPS. Integrated GPUs get
   2 cascades, a 1024 shadow map, 60 m shadow distance and half practical
   light range (`BISTRO_PROFILE=full` restores the full settings).

The ablation below varied one cost at a time against the full profile
(GPU ms per pass, frame ms):

| Cell | FPS | Frame ms | Main pass | Shadows | Prepass |
| --- | ---: | ---: | ---: | ---: | ---: |
| base (full profile) | 16.0 | 62.7 | 25.4 | 9.1 | 4.4 |
| no practical lights (78 point lights) | 19.3 | 51.8 | 16.2 | 8.6 | 4.2 |
| light range x0.5 | 18.0 | 55.6 | 19.4 | 8.7 | 4.7 |
| no sun shadows | 23.6 | 42.4 | 23.4 | 0 | 4.6 |
| shadow filter Hardware2x2 | 16.2 | 61.6 | 24.6 | 9.0 | 4.4 |
| 2 cascades, 1024, 60 m | 19.0 | 52.5 | 24.8 | 4.0 | 4.3 |
| no interior scene | 19.4 | 51.6 | 22.9 | 6.6 | 3.2 |
| no atmosphere IBL | 18.3 | 54.6 | 21.4 | 8.7 | 4.2 |
| static env map instead of atmosphere | 19.1 | 52.3 | 22.1 | 8.6 | 4.2 |
| no transmission | 17.0 | 59.0 | 25.7 | 8.5 | 4.9 |
| no bloom | 16.6 | 60.1 | 25.4 | 8.5 | 4.1 |
| GPU occlusion culling | 15.7 | 63.5 | 25.1 | 6.8 | 3.5 + 0.5 |
| floor (no lights, sun shadows, IBL, bloom, transmission) | 42.5 | 23.5 | 10.5 | 0 | 5.2 |
| **tuned = `igpu` profile** | **22.3** | **44.9** | **18.3** | **3.1** | **3.5 + 0.4** |

The three biggest costs:

1. Sun shadows: three 2048² cascades.
2. The clustered practical lights in the main pass.
3. Full-resolution shading on a 96-EU GPU.

Bevy's two-phase occlusion culling (`BISTRO_OCCLUSION_CULLING=1`) lowers
shadow and prepass time but costs more than it saves here, so it stays off.

For an Iris Xe, the best remaining setting is CACAO (4.6 ms) or VBAO
(5.5 ms) for AO. CORTAO costs 9.2 ms. FSR 3.1 is not worth it at 1920x1200
on this GPU.

## DX12 root cause: bindless materials were off

A Chrome trace of the demo (the `trace` feature, wgpu-core and wgpu-hal
spans enabled), AMD RX 6850M XT, same cell on both backends, per frame:

| Span | DX12 calls | DX12 ms | Vulkan calls | Vulkan ms |
| --- | ---: | ---: | ---: | ---: |
| `Queue::write_buffer` | 2,733 | 36.8 | 111 | 1.0 |
| of which `StagingBuffer::new` | 2,751 | 20.6 | 124 | 0.2 |
| `Device::create_bind_group` | 1,879 | 10.5 | 131 | 0.6 |
| `CommandEncoder::finish` | 24 | 38.1 | 23 | 6.1 |
| `write_binned_instance_buffers` (all phases) | 5 | 38.7 | 5 | 0.6 |
| `prepare_preprocess_bind_groups` | 1 | 16.1 | 1 | 0.4 |

(The trace itself slows both backends; the ratios are what matter.)

DX12 did about 20 times as many buffer writes and bind-group creations. Bevy
only uses bindless materials when the device can bind `(textures + samplers)
× slab size` samplers per shader stage. In this demo `StandardMaterial`
counts 18 of those, and Bevy's slab size is 2048. D3D12's shader-visible
sampler heap holds 2048, so Bevy turned bindless off on every DX12 device.
Every Bistro material became its own bind group and its own batch, and every
batch set writes its own small buffers each frame. A DX12 staging buffer
costs about 7.5 µs to create, against about 2 µs on Vulkan.

The fix patches `bevy_render` and `bevy_render_macros` (`patches/`, described
in `patches/README.md`). The slab size now follows the device: 64 on DX12,
2048 on Vulkan as before.

| GPU | Backend | Before | After | Render-graph record |
| --- | --- | ---: | ---: | --- |
| RX 6850M XT | DX12 | 34.6 FPS | 70.4 FPS | 17.8 -> 4.5 ms |
| RX 6850M XT | Vulkan | 75.2 FPS | 75.1 FPS | 1.8 -> 1.8 ms |
| Iris Xe | DX12 | 4.8 FPS | 15.9 FPS | 121 -> 27 ms |
| Iris Xe | Vulkan | 21.3 FPS | 21.0 FPS | 4.6 -> 4.8 ms |

AMD DX12 now runs close to Vulkan. The Iris Xe on DX12 still spends 27 ms
recording and 21 ms submitting per frame on driver 31.0.101.3962, so Vulkan
stays the better choice there.
