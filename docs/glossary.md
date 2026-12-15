# Glossary

One term, one meaning. The documents, the comments and the words on screen
use these names and no others for these things.

| Term | Meaning |
| --- | --- |
| **render target** | A rendering technique the engine offers and the application selects: an ambient occlusion technique, an upscaler, a lighting technique ([targets.md](targets.md)). |
| **demo** | What a person picks in the main menu and runs: an official scene pack installed into `packs/` (several of them converted from Unreal showcase levels). The Proving Ground, the one pack that ships in the repository, is a test ground the main menu lists only with `--debug` or `BRT_DEBUG=1`; it opens by name at any time. |
| **pack** | A demo's folder: its manifest (`pack.toml`) and its files ([packs.md](packs.md)). |
| **scene** | What is on screen while a demo runs. |
| **layer** | A part of a scene that is switched on and off while it runs. |
| **launcher** | The window that picks the GPU and the graphics API before the demo starts (`bevy_render_launcher`). |
| **main menu** | The screen the demo opens on: the chosen demo, the strip of demos, System (`crates/demo/src/main_menu.rs`). |
| **strip** | The row of demo tiles along the foot of the main menu. |
| **tile** | One demo in the strip, or in the grid that "All demos" opens. |
| **Esc menu** | The menu that Esc opens over a scene: Resume, Run benchmark, Main menu, Quit to desktop. |
| **menu bar** | The settings menus along the top of a scene: General, Scene, Graphics, Display, Debug. |
| **download** | To bring a demo's files from its publisher. |
| **install** | To put downloaded files into a pack's folder, checked and prepared. |
| **GPU** | The graphics device. "GPU memory" is its memory. |
| **benchmark** | A measured run of a demo, started from the main menu or the Esc menu. |
| **Fly, Walk, Static** | The three camera modes. Every scene opens in Fly. |
| **dev API** | The local interface that sets, reads and captures what a person can, with or without a window ([dev-api.md](dev-api.md)). |
| **terrain** | Ground the engine makes while it runs, from noise and hand-laid shapes (`bevy_terrain2`, [terrain.md](terrain.md)). Not a scene file's ground. |
| **mark** | A name a terrain's shape leaves where it lies (`bed`, `path`, `pond`), which layers lie on and growth rules keep off. |
| **species** | A kind of plant the engine grows (`bevy_vegetation`, [vegetation.md](vegetation.md)). |
| **growth rule** | How a species or a rock is placed over a terrain: how thickly, how far apart, on what ground ([scatter.md](scatter.md)). |

A claim in these documents is one of three kinds, and says which:

- **Implemented** or **Done**: built, and run on the hardware the text names.
- **Planned**: decided and not built.
- **Open** or **Not seen**: not done, or not confirmed.
