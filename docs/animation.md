# Animated files

A pack's scene file can carry an animation, and the demo plays it with
Bevy's own animation player: `animated = true` on a `[[file]]`
([`packs.md`](packs.md)). Nothing of this is a renderer of ours. The glTF
loader puts an `AnimationPlayer` where the animated nodes hang; the demo
gives it the file's first clip, repeating
(`scenes::play_scene_animations`).

The Proving Ground's flag is one: a skinned strip of cloth, in
`range.glb`.

Intel's animated knight was a layer of Sponza, converted from a baked
animation to morph targets and their weights. It was dropped on 13 December
2026, with its conversion scripts; Bevy's morph targets
are still tested with every upscaler (`crates/bevy_upscalers/tests/app.rs`).

## What it does not do yet

- **One clip, always playing.** No way to pause it, scrub it or pick
  another from the menus or the dev API.
