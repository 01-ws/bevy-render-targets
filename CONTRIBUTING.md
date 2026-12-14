# Working on this project

Setup is in the [README](README.md#getting-started). Scope and design
principles are in [docs/roadmap.md](docs/roadmap.md). The list of open work is
[docs/remaining-work.md](docs/remaining-work.md). The demo's controls and
environment variables are in [docs/bistro.md](docs/bistro.md).

## Contributions

Contributions are not being considered until after the initial release; the
plugin is changing too quickly for outside patches to land cleanly. Feature
requests and RFEs are welcome as issues, with `[FEATURE]` or `[RFE]` in the
title.

## Commands

```text
cargo build -p bistro_demo                       # dev build (optimized, debug info)
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace -- --test-threads=1       # GPU tests; WGPU_ADAPTER_NAME picks the GPU
cargo xtask dist                                 # dist/Bistro (Windows) or dist/Bistro.app (macOS)
dist/Bistro/bistro_demo.exe --benchmark          # one camera tour, result in the Esc menu
```

## What goes into the project, and what does not

- **Assets** are in `assets/`. All but the Proving Ground are third-party
  work under their own licences ([assets/README.md](assets/README.md)). The
  Proving Ground, the Harbour and the Forest are the demos whose files are
  here (the Harbour's and the Forest's materials are ambientCG's, CC0). The
  Classroom and Sponza have their manifests here, and the demo downloads
  their files from their publishers. The Bistro is a pack in a repository
  of its own ([docs/packs.md](docs/packs.md)) and carries its own licence
  files. The Bistro is CC BY 4.0, which asks for changes to be stated: after a change to
  `scripts/prepare_bistro.js` or `crates/bistro_texprep`, update
  `ATTRIBUTION.md` in the Bistro's pack (`bevy-brt-demo-bistro`).
- **Vendor SDKs and their DLLs** are never added to the project or handed
  out with it. A script downloads them or the developer places them, in
  `vendor/`, which git ignores ([vendor/README.md](vendor/README.md)).
- **Third-party notices**: a new dependency, technique taken from a paper or
  asset gets an entry in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
- **Build output** (`target/`, `dist/`, `release/`) is ignored.
- **A release package** contains no scripts.

## Under version control

The `.bin` and `.ktx2` files are meant to be Git LFS objects;
`.gitattributes` says so. Run `git lfs install` before the first `git add`.
One of them is over the 100 MB that some hosts allow for an ordinary file.

Some source files have CRLF line endings and some LF; `.gitattributes` turns
conversion off. Keep each file's own.

## Testing and measuring

- Settings are selector rows that list only what the GPU, driver and API can
  run. Do not hide a technology on a guess about hardware; let it report why
  it is unavailable.
- Measure on an idle machine. An integrated GPU shares its power budget with
  the CPU, so a compile in the background lowers its numbers.
- A dev build on DX12 loads the D3D12 debug layer: set `WGPU_VALIDATION=0`
  for timing, or time the `dist` build.
- Screenshots depend on where the clouds have drifted: set
  `BISTRO_CLOUD_SHADE=0` and `BISTRO_AUTO_EXPOSURE=0` for pictures that must
  match.
- Judge Solari in a shaded view and at night as well as in the sun.
- The benchmark presents without vsync; playing presents with it.
  `BISTRO_PRESENT=vsync|immediate|mailbox` fixes the mode.
- The numbers in `docs/` say which GPU and API they were measured on. State
  the same for new ones, and say which targets were not run.
