# Shipping notes: SDKs, features, and runtime files

The `bevy_render_targets` default build must stay vendor-free: no vendor SDK is
compiled in and nothing is downloaded for a target that cannot use it. The demo's
default feature set does install the pinned FSR 4/XeSS runtime DLLs on Windows x64
(`auto-install`), which it loads at runtime. On any other platform those features
are inert. DLSS remains a separate build-time opt-in.

## Feature matrix

| Build | Extra dependency | Runtime files to ship | License gate |
| --- | --- | --- | --- |
| `bevy_render_targets` (default) | none | none | none |
| `--features upscaling` | `bevy_upscalers` (FSR 3.1, WGSL) | none | MIT / FSR 3.1 notices |
| `--features dxc` | Bevy static DXC | none (statically linked) | Bevy/Bevy DXC notices |
| `--features fsr4` | `fsr-sdk` + AMD signed DX12 runtime | `amd_fidelityfx_upscaler_dx12.dll`, `amd_fidelityfx_loader_dx12.dll` | AMD FSR SDK license |
| `--features xess` | Intel XeSS SDK runtime | `libxess.dll` | Intel XeSS SDK license |
| `--features dlss` | `bevy_upscalers` with DLSS | `nvngx_dlss.dll`, `nvngx_dlssg.dll` | NVIDIA DLSS developer license |
| `--features solari` | `bevy_solari`, no vendor runtime | none | Bevy's MIT OR Apache-2.0 |
| `--features full` | `dlss` + `dxc` + `fsr4` + `xess` + `solari` | all vendor DLLs above | all three vendor licenses |

`dlss` implies `upscaling`; `full` implies `dlss` + `dxc` + `fsr4` + `xess` + `solari`.
`bistro_demo` defaults to `upscaling` + `dxc` + `fsr4` + `xess` + `solari`.
FSR 3.1, FSR 4 and XeSS are compiled in. FSR 4 and XeSS load only if their
signed runtime DLLs are found. On Windows x64 the build downloads the pinned
archives and keeps only those DLLs (`auto-install`); on any other platform it
downloads nothing. DLSS remains
opt-in through `full` because of its build-time SDK download.

## FSR 3.1

`bevy_upscalers` implements FSR 3.1 in WGSL. There is no AMD DLL and no SDK
checkout, so the `upscaling` feature can be built and shipped without a vendor
agreement. Keep the FidelityFX / FSR MIT notice with the other third-party
notices.

FSR 3.1 needs wgpu's `SUBGROUP` feature. Vulkan exposes it directly. On DX12
wgpu can expose it only with DXC. Enable Bevy's `statically-linked-dxc` feature
(the `full` feature does this) or ship `dxcompiler.dll`. With DXC, FSR is
available and renders on DX12; without it, `FrameGenSupport.fsr` is false and
the selector falls back to off.

## DLSS

The `dlss` feature links NVIDIA's NGX loader and downloads the SDK at build time
(`auto-install`) unless `DLSS_SDK` points at a local checkout. The SDK is never
committed; `.gitignore` excludes `/target`, where the auto-install places it.

Before shipping:

1. Accept NVIDIA's DLSS developer license and register the application.
2. Replace `bevy_render_targets::DLSS_PROJECT_ID` with the game's own stable UUID
   (never change it after release).
3. Copy only the runtime DLLs from the SDK's
   `lib/Windows_x86_64/rel` directory next to the executable:
   - `nvngx_dlss.dll` (Super Resolution)
   - `nvngx_dlssg.dll` (Frame Generation, only if you ship FG)
   - `nvngx_dlssd.dll` (Ray Reconstruction, only if you ship Solari with the
     DLSS RR denoiser). A build with the `dlss` feature downloads it with
     the rest of the SDK, and `cargo xtask dist` packages it ("Vendor
     runtimes (Windows)" below).
     Without it Ray Reconstruction runs where NVIDIA's driver has its own
     copy and reports "runtime not found" elsewhere.
4. Do not redistribute the SDK archive, headers, import libraries, or samples.
5. On DX12, set `RenderPlugin::render_creation` to
   `bevy_upscalers::render_creation` before `DefaultPlugins`.
6. Keep the feature off for builds that must not depend on NVIDIA binaries.

At runtime `bevy_upscalers` searches the executable's directory and, when
`CARGO_MANIFEST_DIR` is set, the auto-installed SDK under `target/`. A directly
launched editor/debug executable may need `CARGO_MANIFEST_DIR` or explicit
`DlssSettings::library_paths`.

## CACAO

CACAO has no runtime files. The WGSL port is covered by the AMD FidelityFX MIT
notice in [`../THIRD_PARTY_LICENSES.md`](../THIRD_PARTY_LICENSES.md).

## HBAO and HBAO+

HBAO is the published algorithm written in WGSL here: no runtime files, the
notice is in `THIRD_PARTY_LICENSES.md`, and a patent note (US 8,878,849 B2)
is in `bistro.md`, "HBAO".

HBAO+ is not in any build. It is planned as a DX12-only opt-in target, and its
licence and notices are cleared. It is to have a feature of its own, NVIDIA's
`GFSDK_SSAO_D3D12` library next to the executable, its notice in
`THIRD_PARTY_LICENSES.md`, and nothing of it in a build without the feature.
The plan is in `remaining-work.md`, "Platform work".

## FSR 4 (DX12)

`fsr4` enables the native FSR SDK path through `crates/bevy_upscalers`. The
runtime is loaded explicitly from `amd_fidelityfx_upscaler_dx12.dll`; deploy it
(and `amd_fidelityfx_loader_dx12.dll`) next to the executable, or set
`BEVY_RENDER_TARGETS_FSR4_DLL`. The loader selects FSR 4.1.2 on supported Radeon hardware, including the
RX 6850M XT, and selects its 3.1.6 provider elsewhere. The integration accepts
only a 4.x provider and reports FSR 4 unavailable otherwise.

For a release, `cargo xtask dist --ffx-sdk <dir>` (or `FFX_SDK`) takes both
DLLs from the extracted FidelityFX SDK. `scripts/stage_vendor_runtimes.ps1`
copies them into `target/release` and `target/debug` for development runs; a
release does not need it. On Windows x64 a build with `auto-install`
provisions both into `target/vendor-runtimes/`. The `fsr4` feature of
`bevy_render_targets` turns `auto-install` on, so the dist build has it too.
Development builds find the DLLs there, and `cargo xtask dist` takes them
from there.

## XeSS (DX12)

`xess` enables the native Intel XeSS path through `crates/bevy_upscalers`. The
runtime is loaded from `libxess.dll`; deploy it next to the executable, or set
`BEVY_RENDER_TARGETS_XESS_DLL`. XMX is selected automatically on Arc; DP4a is used on other
SM 6.4-capable GPUs, including the Iris Xe and RDNA 2 hardware in this
workspace. For a release, `cargo xtask dist --xess-sdk <dir>` (or `XESS_SDK`)
takes it from the extracted SDK; `scripts/stage_vendor_runtimes.ps1` stages
it for development runs. On Windows x64 a build with `auto-install` (which the
`xess` feature of `bevy_render_targets` turns on) provisions it into
`target/vendor-runtimes/`. Development builds find it there, and `cargo xtask
dist` takes it from there. XeSS also runs on Vulkan on Windows (see
[`support_matrix.md`](support_matrix.md)).

## MetalFX

Part of macOS (13 or later): nothing to ship and no licence gate. Validated on
an Apple A18 Pro. The MetalFX Denoiser (Solari's denoiser and upscaler in
one) needs macOS 26 or later; on an older system it is reported unavailable.

## Not implemented

FSR 4 runs on DX12 only: its Vulkan path is not wired. FSR 3.1 (WGSL) and XeSS
are the Vulkan options.

## Packaging a release (`cargo xtask dist`)

One command on every OS, and no scripts in the package: `cargo xtask dist`
builds the `dist` profile and writes `dist/Bistro` (`dist/Bistro.app` on
macOS). See the README for the package's contents.

### Vendor runtimes (Windows)

The SDKs and their DLLs are never part of the repository. A developer gets
them with `scripts/fetch_vendor_sdks.ps1` (FSR, XeSS and the DLSS runtime
DLLs, into the git-ignored `vendor/`) or places them there. A build with the
`dlss` feature downloads the DLSS static library. `vendor/README.md`
has the table of files and sources.

For each DLL the task looks first in the SDK folder given
(`--ffx-sdk` / `FFX_SDK` for the two FSR 4 DLLs, `--xess-sdk` / `XESS_SDK` for
`libxess.dll`; searched recursively, x64 first). Then it looks anywhere under
`vendor/`, then in `target/vendor-runtimes/`, `target/dist` and
`target/release`, and last, for DLSS, in its SDK folder
under `target`. A DLL that is found nowhere is left out with a warning, and
that upscaler is unavailable in the package.

A package that carries a vendor DLL is passed on under that vendor's terms
for the DLL; one built with an empty `vendor/` and without the `dlss`
feature carries none.

### What the launcher adds for players

- `game.log` in a folder named after the game (`%APPDATA%\Bistro`,
  `~/Library/Application Support/Bistro`, `~/.config/Bistro`): everything
  the game prints, with a panic's backtrace. The run before is kept as
  `game.previous.log`. This is the file to ask a player for.
- A Benchmark button (`[[modes]]` in `launcher.toml`), which starts the game
  with `--benchmark`. The same benchmark is in the game's Esc menu, for
  players who never see the launcher's menu (one GPU with one API).

### macOS: the bundle, signing and notarisation

`dist/Bistro.app` has the launcher as its executable, the game beside it in
`Contents/MacOS`, and `launcher.toml`, the assets and the licence files in
`Contents/Resources`. Nothing is written into the bundle at runtime:
screenshots and benchmark results go to `~/Pictures/Bistro`, the log
to `~/Library/Application Support/Bistro`. The bundle needs
macOS 13 (MetalFX).

Without `--sign` the bundle is signed ad hoc. That runs on the Mac that built
it and on Macs it is copied to by means that do not quarantine it (`scp`,
`rsync`, a USB stick). A copy that was downloaded with a browser is
quarantined, and Gatekeeper refuses an ad hoc signature. The player has to
allow it under System Settings > Privacy & Security, or remove the
quarantine (`xattr -dr com.apple.quarantine Bistro.app`).

For a download that opens with a double-click it has to be signed with a
Developer ID and notarised. This needs an Apple Developer Program membership;
the certificate and the credentials are the publisher's, and nothing of them
is kept in the repository.

1. Sign while packaging. The task signs the game, then the bundle, with the
   hardened runtime and a secure timestamp:
   ```sh
   cargo xtask dist --sign "Developer ID Application: Your Name (TEAMID)"
   ```
2. Zip it the way Apple's tools expect, and submit it:
   ```sh
   ditto -c -k --keepParent dist/Bistro.app Bistro.zip
   xcrun notarytool submit Bistro.zip --keychain-profile <profile> --wait
   ```
   `<profile>` is a credential stored once with
   `xcrun notarytool store-credentials`.
3. Staple the ticket to the bundle, and zip it again for distribution:
   ```sh
   xcrun stapler staple dist/Bistro.app
   ditto -c -k --keepParent dist/Bistro.app Bistro.zip
   ```
4. Check what a player's Mac will decide:
   ```sh
   spctl --assess --type execute --verbose dist/Bistro.app
   ```

Not verified here: the validation Mac has no Developer ID, so only the ad hoc path has
been run. On that path `codesign --verify --deep --strict` passes, and the bundle starts
through its launcher. The hardened runtime may need entitlements if a later
dependency loads unsigned code; the game as it is loads none.

## Release checklist

1. Build the default and `upscaling` configurations without any vendor SDK.
2. Build `dlss` only after NVIDIA's terms are accepted.
3. Run the renderer lab on Vulkan and DX12:
   ```powershell
   cargo run -p bevy_render_targets --example renderer_lab
   cargo run -p bevy_render_targets --features upscaling --example renderer_lab
   cargo run -p bevy_render_targets --features dlss --example renderer_lab
   ```
4. Package with `cargo xtask dist`, with `--ffx-sdk` / `--xess-sdk` for the
   vendor runtimes, and check their notices are in `THIRD_PARTY_LICENSES.md`.
5. Verify the menu bar only offers techniques reported by
   `RendererCapabilities`, and that unsupported selections fall back.
6. Smoke-test camera cuts, thin geometry, alpha-tested foliage, particles, and
   UI for ghosting and disocclusion artifacts.
