# bevy_render_scatter

Scatter for Bevy 0.20: a forest, grass, moss, anything that is a few meshes
many times. A table holds every copy a scene places, in cells, and each
mesh at several levels of detail. One rule decides as the game runs what of
it is drawn, from where the camera is. A copy gets the level its size on
screen can show, copies too small to tell apart are thinned, and cells come
and go as the camera moves. The copies drawn are plain entities that Bevy's own
instancing draws.

```rust
app.add_plugins(ScatterPlugin);
app.insert_resource(ScatterDetail::HIGH);
commands.spawn((Camera3d::default(), ScatterViewer));
commands.spawn(Scatter {
    table: asset_server.load("forest.scatter"),
    prototypes: asset_server.load("trees.glb"),
});
```

The rule, the file format, what it is not, and how a table is made:
[docs/scatter.md](../../docs/scatter.md).

It builds against unpatched Bevy and needs nothing else of this repository.
