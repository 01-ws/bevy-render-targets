# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `auto-install` also provisions the FSR 4 and XeSS runtime DLLs on Windows x64 when `fsr4` / `xess`
  is enabled. The build downloads the pinned SDK archives, takes the DLLs out, checks them by SHA-256
  and caches them in `target/**/vendor-runtimes/`. The runtime looks there last, from the executable's
  position, and loads a cached file only when it hashes to its pin. `BEVY_UPSCALERS_NO_RUNTIME_DOWNLOAD`
  skips the download.
- `FrameGenError::RuntimeMissing`, and `UpscalerStatus::fsr4_runtime_missing` /
  `xess_runtime_missing` / `runtime_missing()`: a runtime that is not deployed is told apart from a GPU
  or platform that cannot run the technique.

## 0.1.0

The first version of this crate. It is derived from `bevy_framegen` 0.1.1.

### Added

- `Upscaling`: temporal upscaling and anti-aliasing of a camera with AMD FSR 3.1 or NVIDIA DLSS Super
  Resolution, on Vulkan and DirectX 12.
- `FrameGeneration`: generated frames between the rendered ones with AMD FSR 3.1 or NVIDIA DLSS Frame
  Generation (multi frame generation included), presented evenly spaced by a thread of its own,
  without moving the user interface.
- `FrameGenSupport` says what runs on the device, `FrameGenerationStats` what was presented.
- FSR 1 on every backend: EASU and RCAS behind a small TAA pass.
- FSR 4 on DirectX 12, through AMD's signed runtime.
- XeSS on DirectX 12 and Vulkan, through Intel's signed runtime.
- MetalFX temporal upscaling, and its denoised scaler, on Metal.
- DLSS Ray Reconstruction as a denoiser.
