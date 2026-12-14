# Forest

The Forest has no scene file: its ground, trees, grass, stones and water are
made by the engine while it runs, from `pack.toml`, and are under the
repository's MIT licence. The look of their surfaces is from ambientCG's
materials, made into the textures in `textures/` by
`scripts/forest/make_forest.py` of this repository at a reduced size
(colour and cut-outs at 1024 pixels a side, normals and the rest at 512).

| Material | On | Source | Licence |
| --- | --- | --- | --- |
| Ground 078 | The forest floor | <https://ambientcg.com/a/Ground078> | CC0 1.0 |
| Ground 037 | The moss, and the clearing's grass | <https://ambientcg.com/a/Ground037> | CC0 1.0 |
| Rock 064 | Bare rock, and the boulders | <https://ambientcg.com/a/Rock064> | CC0 1.0 |
| Ground 076 | The path and the stream's banks | <https://ambientcg.com/a/Ground076> | CC0 1.0 |
| Gravel 042 | The stream's bed and the pond's | <https://ambientcg.com/a/Gravel042> | CC0 1.0 |
| Bark 001 | The broadleaved trees' bark | <https://ambientcg.com/a/Bark001> | CC0 1.0 |
| Bark 006 | The spruces' bark | <https://ambientcg.com/a/Bark006> | CC0 1.0 |
| Leaf Set 024 | The broadleaved trees' leaves | <https://ambientcg.com/a/LeafSet024> | CC0 1.0 |
| Leaf Set 019 | The spruces' needles | <https://ambientcg.com/a/LeafSet019> | CC0 1.0 |
| Foliage 001 | The grass | <https://ambientcg.com/a/Foliage001> | CC0 1.0 |

Created by ambientCG (<https://ambientcg.com>, Lennart Demes) and released
under the Creative Commons CC0 1.0 Universal licence
(<https://creativecommons.org/publicdomain/zero/1.0/>). CC0 asks for no
attribution; the credit is given because it is due.

The script takes each from its `1K-JPG` archive as ambientCG serves it,
held against the size and SHA-256 written in the script.
