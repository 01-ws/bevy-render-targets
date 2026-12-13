# bevy_render_geometry_cache

Geometry caches for Bevy 0.20: plays a mesh that is a different mesh every
frame (a fluid simulation's surface, a baked collapse) from a compact
streamed file. Bevy's own animation moves a mesh's bones or blends its morph
targets and has nothing for this.

```rust
app.add_plugins(GeometryCachePlugin);
commands.spawn((
    GeometryCachePlayer::new(asset_server.load("flood.geocache")),
    MeshMaterial3d(material),
));
```

The file format, the converter from Alembic, and what it does not do yet:
[docs/geometry-cache.md](../../docs/geometry-cache.md).

It builds against unpatched Bevy and needs nothing else of this repository.
