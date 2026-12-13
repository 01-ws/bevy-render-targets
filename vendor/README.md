# Vendor SDKs

This folder is where the vendor SDKs and their runtime DLLs go on a
developer's machine. Git ignores everything in it except this file: **no SDK
and no vendor DLL is part of this project**, and none is ours to pass on.
Each comes from its vendor, under the vendor's licence.

Nothing here is needed to build or run. On Windows x64 the build provisions
the FSR 4 and XeSS runtimes by itself (see "Provisioned by the build" below),
and the `dlss` feature downloads the DLSS SDK. Without a runtime DLL the
technology it belongs to is left out of the settings, with the reason. For
FSR 4 and XeSS that reason is flagged as a missing runtime, which the
benchmark reports as a failure rather than as unavailable. FSR 1, FSR 3.1,
MetalFX, Solari with the SVGF denoiser and every ambient occlusion technique
are built in.

| Technology | Files the game loads | SDK | Path in the SDK | Licence to read |
| --- | --- | --- | --- | --- |
| AMD FSR 4 (DX12) | `amd_fidelityfx_upscaler_dx12.dll`, `amd_fidelityfx_loader_dx12.dll` | AMD FSR SDK 2.4.0 | `Kits/FidelityFX/signedbin` | `docs/license.md` |
| Intel XeSS (DX12, Vulkan) | `libxess.dll` | Intel XeSS SDK 3.0.2 | `bin` | `LICENSE.txt` |
| NVIDIA DLSS | `nvngx_dlss.dll` (upscaling), `nvngx_dlssg.dll` (frame generation), `nvngx_dlssd.dll` (Ray Reconstruction) | NVIDIA DLSS SDK 310.9.16 | `lib/Windows_x86_64/rel` | `LICENSE.txt` |

Apple MetalFX is part of macOS and needs nothing. NVIDIA HBAO+ is not used.

## By script (Windows)

```text
powershell -ExecutionPolicy Bypass -File scripts\fetch_vendor_sdks.ps1
powershell -ExecutionPolicy Bypass -File scripts\fetch_vendor_sdks.ps1 -Only fsr,xess
```

It downloads from the vendors' own GitHub repositories into this folder
(FSR 254 MB, XeSS 77 MB, DLSS 115 MB) and checks every DLL against the hash
of the one this workspace was validated with. Running it again does nothing
for what is already there. By running it you accept the three licences
named in the table; leave a vendor out with `-Only`.

## By hand (any OS)

Download the SDK from its vendor and extract it anywhere under this folder,
or copy only the DLLs here. The folder is searched to any depth for the file
names in the table, so the layout does not matter.

| SDK | Where | What to take |
| --- | --- | --- |
| AMD FSR SDK 2.4.0 | <https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK>, tag `v2.4.0` ("Source code (zip)"); overview at <https://gpuopen.com/amd-fsr-sdk/> | the two DLLs from `Kits/FidelityFX/signedbin` |
| Intel XeSS SDK 3.0.2 | <https://github.com/intel/xess/releases/tag/v3.0.2>, `XeSS_SDK_3.0.2.zip` | `bin/libxess.dll` |
| NVIDIA DLSS SDK 310.9.16 | <https://github.com/NVIDIA/DLSS>, tag `v310.9.16` | the three DLLs from `lib/Windows_x86_64/rel` |

An SDK kept somewhere else works too: `--ffx-sdk <dir>` and
`--xess-sdk <dir>` on `cargo xtask dist`, or the environment variables
`FFX_SDK` and `XESS_SDK`.

## Provisioned by the build (FSR 4, XeSS)

On Windows x64, `bevy_upscalers`' `auto-install` feature, which the `fsr4`
and `xess` features of `bevy_render_targets` (and so the demo's default
build) turn on, provisions those runtimes without this folder. The build
script of `crates/bevy_upscalers` downloads the same pinned archives as
`scripts\fetch_vendor_sdks.ps1` (XeSS 77 MB, checked by SHA-256; the FSR tag
archive about 250 MB, which has no fixed hash). It takes only the DLLs out,
checks each against its pinned SHA-256 and caches them, once, in
`target/vendor-runtimes/FidelityFX-SDK-2.4.0/` and
`target/vendor-runtimes/XeSS_SDK_3.0.2/`. It deletes the archives. The game
looks there after the environment variable, its own folder, the current
folder and `target/runtime`, and loads a cached file only when it hashes to
its pin (`docs/fsr4.md`, `docs/xess.md`). Building with the feature accepts
the vendor's licence for the files, as running the script does.

Without the network, put the archive (`FidelityFX-SDK-v2.4.0.zip`,
`XeSS_SDK_3.0.2.zip`) in that folder and build again, or set
`BEVY_UPSCALERS_NO_RUNTIME_DOWNLOAD` to skip provisioning.

## Building with DLSS

DLSS needs its SDK at build time: the `dlss` feature links NVIDIA's static
library. A build with that feature downloads the pinned SDK files into
`target/dlss-sdk` by itself (the build script of `crates/bevy_upscalers`,
checked by SHA-256). To use a checkout of the SDK instead, set `DLSS_SDK` to
it.

```text
cargo build -p bistro_demo --features dlss
```

## Using what is here

- `cargo xtask dist` looks here for each DLL (after an SDK named on the
  command line or in the environment), then in `target/vendor-runtimes/`, and
  copies what it finds into the package. A package built with neither carries
  no FSR 4 or XeSS DLL.
- `scripts\stage_vendor_runtimes.ps1` copies the DLLs from here into
  `target\release` and `target\debug`, for running development builds.

A package that contains a vendor DLL is distributed under that vendor's
terms as far as the DLL goes; see `THIRD_PARTY_LICENSES.md`.
