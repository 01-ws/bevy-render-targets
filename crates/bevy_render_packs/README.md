# bevy_render_packs

A scene as a folder with a manifest. The application finds its packs at run
time, lists them, and loads the one it is asked for through Bevy's asset
server. Adding or dropping a scene is adding or dropping a folder.

The manifest, `pack.toml`, is data only: the glTF files that make the scene,
its static cameras, where its sun stands, the view's field of view, far plane
and exposure. [`docs/packs.md`](../../docs/packs.md) has every field.

`bistro_demo` in this workspace is built on this crate and nothing more
private than it: what the demo does with a pack, a game can do.
