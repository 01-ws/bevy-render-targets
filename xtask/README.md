# xtask

Workspace tasks behind `cargo xtask`.

```text
cargo xtask dist              # build and package dist/Bistro (dist/Bistro.app on macOS)
cargo xtask dist --no-build   # package what target/dist already has
cargo xtask dist --clean      # empty the output folder first
cargo xtask dist --sign ID    # macOS: sign with a Developer ID identity
```

`dist` builds the `dist` profile (fat LTO, stripped) with `full` on Windows and
Linux, builds the launcher separately so it does not inherit the demo's DXC,
and copies the executables, assets, licences and any vendor runtime DLLs found
in `vendor/`.

Packaging and signing details are in
[docs/shipping.md](../docs/shipping.md).
