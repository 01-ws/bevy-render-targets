"""Makes the Forest's textures from ambientCG's materials.

    python scripts/forest/make_forest.py assets/packs/forest

The Forest has no scene file: its ground is made by bevy_terrain and its
trees and grass by bevy_vegetation, from its manifest
(assets/packs/forest/pack.toml, docs/forest.md). What it needs from outside
is the look of its surfaces: ground, bark, leaves, needles and grass, which
are materials from ambientCG (https://ambientcg.com, CC0 1.0). MATERIALS
below names them.

Each is downloaded once as ambientCG serves it, held against its size and
SHA-256, and kept in the folder given as the second argument
(target/ambientcg unless said). Its maps go into the pack's textures folder,
smaller, three to a material:

    <name>_colour.jpg   its colour, 1024 pixels a side
    <name>_normal.jpg   its normals (OpenGL's way up), 512
    <name>_data.jpg     red: roughness, green: height, blue: ambient
                        occlusion where it has one; 512
    <name>_opacity.jpg  for leaves, needles and grass: what of the card is
                        the plant; 1024

The engine makes their mip levels when it loads them.
"""
import hashlib
import io
import os
import sys
import urllib.request
import zipfile

from PIL import Image

# Each material: the ambientCG asset, the size in bytes and the SHA-256 of
# its 1K-JPG archive.
MATERIALS = {
    # The ground's layers.
    "floor": ("Ground078", 5482645, "ab21b8c558be116bfc462124bc0e93919901882dae48ea57e5bffac0aedd8e4f"),
    "moss": ("Ground037", 10574958, "4e69db2b7251b1736fa70fe6fe4ab80d64bd220117dd5dd4c7caaead51c2574e"),
    "rock": ("Rock064", 8205462, "560f23fdd24f4abe27f5c272b86e69fd026c3d111e22f60d7fb647306830367b"),
    "dirt": ("Ground076", 10097592, "26f23d8784f3bcd6b2731af3bc1c8a3911594b4128c17ae98ddd03826a32a22a"),
    "gravel": ("Gravel042", 10093776, "a3ba0c5c7ddf7b06a45ce0736cd413546920f282a7b6a300d271c2a8d651b6a6"),
    # The trees and the grass.
    "oak_bark": ("Bark001", 5744336, "a1dbd08cb545b27f42e7208caca06488460de42e27fe34860619d32556e10f60"),
    "spruce_bark": ("Bark006", 9549383, "2eba78074c48f3c718d11b355e02b702ded71c2e2d191d34960f178ad917d3ab"),
    "leaves": ("LeafSet024", 4744373, "5038f0dfb53647b2eed16adb9043f530f82a4fde3321f91ae59df74ba2f7ace1"),
    "needles": ("LeafSet019", 5544781, "3654e5cd156ee99192ca0d006f08bdb6d1470f6a9686be2dfad625b37a135d55"),
    "grass": ("Foliage001", 3899839, "9d24074827b412adcf963b073943852a07324825df60796e85bb91e5d2aceee7"),
}
COLOUR_SIDE, DETAIL_SIDE = 1024, 512


def archive(asset, size, sha256, cache):
    """The bytes of an ambientCG material's 1K-JPG archive: the copy in
    `cache`, or a download."""
    name = f"{asset}_1K-JPG"
    path = os.path.join(cache, name + ".zip")
    if not os.path.isfile(path):
        os.makedirs(cache, exist_ok=True)
        request = urllib.request.Request(f"https://ambientcg.com/get?file={name}.zip",
                                         headers={"User-Agent": "make_forest/1.0"})
        with urllib.request.urlopen(request) as answer, open(path + ".part", "wb") as out:
            out.write(answer.read())
        os.replace(path + ".part", path)
    data = open(path, "rb").read()
    found = hashlib.sha256(data).hexdigest()
    if len(data) != size or found != sha256:
        raise SystemExit(f"{path}: {len(data)} bytes, SHA-256 {found}; expected {size} bytes, {sha256}")
    return data


def maps(data, asset):
    """The maps in an archive, by their kind."""
    found = {}
    with zipfile.ZipFile(io.BytesIO(data)) as zipped:
        names = set(zipped.namelist())
        for kind in ("Color", "NormalGL", "Roughness", "Displacement", "AmbientOcclusion", "Opacity"):
            file = f"{asset}_1K-JPG_{kind}.jpg"
            if file in names:
                found[kind] = Image.open(io.BytesIO(zipped.read(file)))
    return found


def save(image, path, side, mode):
    image.convert(mode).resize((side, side), Image.LANCZOS).save(path, "JPEG", quality=90)


def build(out, cache):
    os.makedirs(os.path.join(out, "textures"), exist_ok=True)
    for name, (asset, size, sha256) in MATERIALS.items():
        found = maps(archive(asset, size, sha256, cache), asset)
        base = os.path.join(out, "textures", name)
        save(found["Color"], base + "_colour.jpg", COLOUR_SIDE, "RGB")
        save(found["NormalGL"], base + "_normal.jpg", DETAIL_SIDE, "RGB")
        grey = lambda kind, fill: (found[kind].convert("L").resize((DETAIL_SIDE, DETAIL_SIDE), Image.LANCZOS)
                                   if kind in found else Image.new("L", (DETAIL_SIDE, DETAIL_SIDE), fill))
        data = Image.merge("RGB", (grey("Roughness", 200), grey("Displacement", 128), grey("AmbientOcclusion", 255)))
        data.save(base + "_data.jpg", "JPEG", quality=92)
        if "Opacity" in found:
            save(found["Opacity"], base + "_opacity.jpg", COLOUR_SIDE, "L")
        print(f"{name}: {asset}")


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "assets/packs/forest"
    here = os.path.dirname(os.path.abspath(__file__))
    cache = sys.argv[2] if len(sys.argv) > 2 else os.path.join(here, "..", "..", "target", "ambientcg")
    build(out, cache)
