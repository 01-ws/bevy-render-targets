# bistro_texprep

Offline preparation for the Bistro textures: it rewrites each single-level
UASTC KTX2 texture as BC7 with a full mip chain, and completes normal maps that
carry only X and Y.

Without mips every texture is sampled at full resolution at any distance. That
aliases high-frequency maps (the pharmacy sign's LED grid becomes flickering
dots under bloom) and thrashes the texture cache, which is worst on integrated
GPUs.

```text
cargo run -p bistro_texprep --release -- packs/bistro/Textures
```

- Level 0 is transcoded from the original UASTC blocks, not re-encoded.
- Level 1 is box-filtered from level 0, in linear light for sRGB data.
- Later levels are generated and encoded with basisu, then transcoded to BC7.
- Normal maps are regenerated with blue rebuilt as `sqrt(1 - x² - y²)`.

Originals move to `<dir>.nomips` unless `--no-backup` is passed. Textures that
already have mips are skipped, so the tool is idempotent; `--redo-normals`
reprocesses normal maps from those originals.

It is run by `scripts/fetch_bistro.ps1` when the assets are rebuilt. The
prepared textures are what the Bistro's pack stores,
so running the tool is not needed to build or play the demo.
