"""Makes the liquids yard: the third yard of the Proving Ground, a pool of
every liquid the water crate has, each stirred by a ball.

    python scripts/liquids/make_liquids.py assets/packs/proving-ground
    python scripts/liquids/make_liquids.py --manifest

The first writes liquids.glb into that folder: the floor, sixteen basins,
a sign by each and the balls, with one animation of twenty-four seconds
that repeats. The second prints the manifest's part of the yard (its
[[water]] sheets, the [[float]] that makes the balls stir, the cameras) to
paste into assets/packs/proving-ground/pack.toml. The water is not in the
file: the engine makes it from the manifest. It needs numpy and Pillow, and
writes the same file every time.

The yard lies to the left of the range: its file is placed at x = -40,
z = -4 (YARD below). Distances are metres, Y is up, and the yard is looked
at from +Z towards -Z, as the range is. What it shows is in docs/internal/liquids.md.
"""

import io
import json
import math
import os
import struct
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont

# Every liquid, in the order of bevy_water2::Liquid::ALL.
LIQUIDS = [
    "water", "ocean", "emerald", "diamond", "swamp", "poison", "lava", "tar",
    "oil", "blood", "mud", "acid", "molten_metal", "glacial", "hot_spring", "mercury",
]
# Liquids that creep: their flow, x and z, in metres a second.
FLOWS = {"lava": (0.08, 0.03), "molten_metal": (0.08, 0.03), "oil": (0.02, 0.01),
         "tar": (0.02, 0.01), "blood": (0.02, 0.01), "swamp": (0.03, 0.0), "poison": (0.03, 0.0)}
# Hot ones sit in dark rock; the rest in pale sand, so a tint shows.
DARK = {"lava", "molten_metal", "tar", "oil", "mud", "blood"}

# Where the yard's file is placed in the pack, and its layout in the file.
YARD = (-40.0, 0.0, -4.0)
PER_ROW, POOL, APART, ROWS_APART = 8, 3.0, 3.5, 4.5
LEVEL, FLOOR = -0.12, -0.8
BALL = 0.25
# The animation: each ball comes back to where it began in this many
# seconds, so the clip repeats without a jump.
LOOP, RATE = 24.0, 30
TIMES = np.arange(int(LOOP * RATE) + 1, dtype=np.float32) / RATE

FLOAT, U32 = 5126, 5125


def pool_at(index):
    """The middle of pool `index` in the file (x, z): rows of eight, the
    first in front."""
    column = index % PER_ROW - (PER_ROW - 1) * 0.5
    return column * APART, -(index // PER_ROW) * ROWS_APART


# ---------------------------------------------------------------- geometry

def geometry(positions, normals, uvs, indices):
    return {
        "p": np.asarray(positions, np.float32).reshape(-1, 3),
        "n": np.asarray(normals, np.float32).reshape(-1, 3),
        "t": np.asarray(uvs, np.float32).reshape(-1, 2),
        "i": np.asarray(indices, np.uint32).reshape(-1),
    }


def merged(parts):
    positions, normals, uvs, indices, base = [], [], [], [], 0
    for part in parts:
        positions.append(part["p"])
        normals.append(part["n"])
        uvs.append(part["t"])
        indices.append(part["i"] + base)
        base += len(part["p"])
    return geometry(np.concatenate(positions), np.concatenate(normals),
                    np.concatenate(uvs), np.concatenate(indices))


def slab(low, high):
    """A box from corner `low` to corner `high`."""
    (x0, y0, z0), (x1, y1, z1) = low, high
    faces = [
        ((1, 0, 0), [(x1, y0, z1), (x1, y0, z0), (x1, y1, z0), (x1, y1, z1)]),
        ((-1, 0, 0), [(x0, y0, z0), (x0, y0, z1), (x0, y1, z1), (x0, y1, z0)]),
        ((0, 1, 0), [(x0, y1, z1), (x1, y1, z1), (x1, y1, z0), (x0, y1, z0)]),
        ((0, -1, 0), [(x0, y0, z0), (x1, y0, z0), (x1, y0, z1), (x0, y0, z1)]),
        ((0, 0, 1), [(x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)]),
        ((0, 0, -1), [(x1, y0, z0), (x0, y0, z0), (x0, y1, z0), (x1, y1, z0)]),
    ]
    positions, normals, uvs, indices = [], [], [], []
    for k, (normal, corners) in enumerate(faces):
        positions += corners
        normals += [normal] * 4
        uvs += [(0, 1), (1, 1), (1, 0), (0, 0)]
        indices += [4 * k, 4 * k + 1, 4 * k + 2, 4 * k, 4 * k + 2, 4 * k + 3]
    return geometry(positions, normals, uvs, indices)


def ball(radius, rings=16, segments=32):
    positions, normals, uvs, indices = [], [], [], []
    for r in range(rings + 1):
        theta = math.pi * r / rings
        for s in range(segments + 1):
            phi = 2 * math.pi * s / segments
            n = (math.sin(theta) * math.cos(phi), math.cos(theta), math.sin(theta) * math.sin(phi))
            positions.append(tuple(radius * v for v in n))
            normals.append(n)
            uvs.append((s / segments, r / rings))
    for r in range(rings):
        for s in range(segments):
            a, b = r * (segments + 1) + s, (r + 1) * (segments + 1) + s
            indices += [a, a + 1, b, b, a + 1, b + 1]
    return geometry(positions, normals, uvs, indices)


def sign(left, top, right, bottom, width, height):
    """A board, its face to +Z and leaning back, showing that part of the
    labels texture."""
    lean = math.radians(25)
    up = (0.0, math.cos(lean), -math.sin(lean))
    normal = (0.0, math.sin(lean), math.cos(lean))
    corners = [(-width / 2, 0.0), (width / 2, 0.0), (width / 2, height), (-width / 2, height)]
    positions = [(x, y * up[1], y * up[2]) for x, y in corners]
    return geometry(positions, [normal] * 4,
                    [(left, bottom), (right, bottom), (right, top), (left, top)], [0, 1, 2, 0, 2, 3])


# ---------------------------------------------------------------- pictures

def png(image):
    out = io.BytesIO()
    image.save(out, "PNG", optimize=True)
    return out.getvalue()


def font(points):
    for name in ("DejaVuSans.ttf", "arial.ttf", "Arial.ttf"):
        try:
            return ImageFont.truetype(name, points)
        except OSError:
            pass
    return ImageFont.load_default()


def labels_texture(texts):
    """The signs, one to a row: the picture, and each text's place in it
    (left, top, right, bottom) with its width over its height."""
    size, row = 1024, 56
    image = Image.new("RGB", (size, size), "white")
    draw = ImageDraw.Draw(image)
    face = font(40)
    where = {}
    for k, text in enumerate(texts):
        wide = int(draw.textlength(text, font=face)) + 24
        draw.text((12, k * row + 6), text, font=face, fill="black")
        where[text] = ((0, k * row / size, wide / size, (k + 1) * row / size), wide / row)
    return png(image), where


# ------------------------------------------------------------------- glTF

class Gltf:
    def __init__(self):
        self.bin = bytearray()
        self.doc = {
            "asset": {"version": "2.0", "generator": "bevy-render-targets scripts/liquids/make_liquids.py"},
            "scene": 0, "scenes": [{"name": "Liquids", "nodes": []}],
            "nodes": [], "meshes": [], "materials": [], "textures": [], "images": [],
            "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 33071, "wrapT": 33071}],
            "accessors": [], "bufferViews": [], "animations": [],
        }
        self.material_of = {}

    def view(self, data, target=None):
        while len(self.bin) % 4:
            self.bin.append(0)
        view = {"buffer": 0, "byteOffset": len(self.bin), "byteLength": len(data)}
        if target:
            view["target"] = target
        self.bin += data
        self.doc["bufferViews"].append(view)
        return len(self.doc["bufferViews"]) - 1

    def accessor(self, array, kind, component=FLOAT, target=None, bounds=False):
        array = np.ascontiguousarray(array)
        accessor = {"bufferView": self.view(array.tobytes(), target),
                    "componentType": component, "count": len(array), "type": kind}
        if bounds:
            flat = array.reshape(len(array), -1)
            accessor["min"] = [float(v) for v in flat.min(axis=0)]
            accessor["max"] = [float(v) for v in flat.max(axis=0)]
        self.doc["accessors"].append(accessor)
        return len(self.doc["accessors"]) - 1

    def material(self, name, colour=(1, 1, 1, 1), rough=0.9, texture=None):
        material = {"name": name, "pbrMetallicRoughness": {
            "baseColorFactor": list(colour), "metallicFactor": 0.0, "roughnessFactor": rough}}
        if texture is not None:
            self.doc["images"].append({"bufferView": self.view(texture), "mimeType": "image/png"})
            self.doc["textures"].append({"sampler": 0, "source": len(self.doc["images"]) - 1})
            material["pbrMetallicRoughness"]["baseColorTexture"] = {"index": len(self.doc["textures"]) - 1}
        self.doc["materials"].append(material)
        self.material_of[name] = len(self.doc["materials"]) - 1

    def mesh(self, name, part, material):
        primitive = {
            "attributes": {
                "POSITION": self.accessor(part["p"], "VEC3", target=34962, bounds=True),
                "NORMAL": self.accessor(part["n"], "VEC3", target=34962),
                "TEXCOORD_0": self.accessor(part["t"], "VEC2", target=34962),
            },
            "indices": self.accessor(part["i"], "SCALAR", U32, target=34963),
            "material": self.material_of[material],
        }
        self.doc["meshes"].append({"name": name, "primitives": [primitive]})
        return len(self.doc["meshes"]) - 1

    def node(self, name, mesh=None, at=None):
        node = {"name": name}
        if mesh is not None:
            node["mesh"] = mesh
        if at is not None:
            node["translation"] = [float(v) for v in at]
        self.doc["nodes"].append(node)
        self.doc["scenes"][0]["nodes"].append(len(self.doc["nodes"]) - 1)
        return len(self.doc["nodes"]) - 1

    def animate(self, channels):
        time = self.accessor(TIMES, "SCALAR", bounds=True)
        samplers, targets = [], []
        for node, values in channels:
            samplers.append({"input": time, "interpolation": "LINEAR",
                             "output": self.accessor(np.asarray(values, np.float32), "VEC3")})
            targets.append({"sampler": len(samplers) - 1, "target": {"node": node, "path": "translation"}})
        self.doc["animations"].append({"name": "liquids", "samplers": samplers, "channels": targets})

    def write(self, path):
        doc = {key: value for key, value in self.doc.items() if value != []}
        while len(self.bin) % 4:
            self.bin.append(0)
        doc["buffers"] = [{"byteLength": len(self.bin)}]
        text = json.dumps(doc, separators=(",", ":")).encode()
        while len(text) % 4:
            text += b" "
        with open(path, "wb") as out:
            out.write(struct.pack("<III", 0x46546C67, 2, 12 + 8 + len(text) + 8 + len(self.bin)))
            out.write(struct.pack("<II", len(text), 0x4E4F534A) + text)
            out.write(struct.pack("<II", len(self.bin), 0x004E4942) + bytes(self.bin))


# ------------------------------------------------------------------- yard

def path(index):
    """Where ball `index` is at each of TIMES, from its pool's middle: two
    slow waves each way whose rates are whole turns of the loop, so it comes
    back to where it began; each ball its own. Within 1 m of the middle."""
    turn = 2 * math.pi * TIMES / LOOP
    seed = index * 1.37 + 0.4
    x = 0.75 * np.sin(2 * turn + seed) + 0.25 * np.sin(5 * turn + seed * 1.7)
    z = 0.75 * np.sin(3 * turn + seed * 2.1 + 0.5) + 0.25 * np.sin(1 * turn + seed * 0.9)
    return x * 1.0, z * 1.0


def name_of(liquid):
    return liquid.replace("_", " ").capitalize()


def make(folder):
    g = Gltf()
    texts = [name_of(liquid) for liquid in LIQUIDS]
    labels, where = labels_texture(texts)
    g.material("concrete", (0.6, 0.58, 0.55, 1), 0.92)
    g.material("sand", (0.82, 0.78, 0.66, 1), 0.95)
    g.material("basalt", (0.12, 0.11, 0.10, 1), 0.9)
    g.material("ball", (0.42, 0.4, 0.38, 1), 0.6)
    g.material("labels", texture=labels, rough=0.8)

    half = POOL / 2
    rows = (len(LIQUIDS) + PER_ROW - 1) // PER_ROW
    left, right = pool_at(0)[0] - half - 2.0, pool_at(PER_ROW - 1)[0] + half + 2.0
    back = pool_at((rows - 1) * PER_ROW)[1]
    ground = [slab((left, -1.2, half), (right, 0.0, 6.0)),
              slab((left, -1.2, back - 4.0), (right, 0.0, back - half))]
    for row in range(rows):
        z = pool_at(row * PER_ROW)[1]
        if row > 0:
            ground.append(slab((left, -1.2, z + half), (right, 0.0, z + ROWS_APART - half)))
        for column in range(PER_ROW + 1):
            x0 = left if column == 0 else pool_at(column - 1)[0] + half
            x1 = right if column == PER_ROW else pool_at(column)[0] - half
            ground.append(slab((x0, -1.2, z - half), (x1, 0.0, z + half)))
    g.node("Liquids floor", g.mesh("Liquids floor", merged(ground), "concrete"))

    sand, basalt, boards, channels = [], [], [], []
    ball_mesh = g.mesh("Liquid ball", ball(BALL), "ball")
    for index, liquid in enumerate(LIQUIDS):
        x, z = pool_at(index)
        basin = slab((x - half, FLOOR - 0.4, z - half), (x + half, FLOOR, z + half))
        (basalt if liquid in DARK else sand).append(basin)
        # Its sign, on the floor behind the pool, leaning back.
        (l, t, r, b), aspect = where[name_of(liquid)]
        board = sign(l, t, r, b, 0.28 * aspect, 0.28)
        board["p"] += np.array([x, 0.01, z - half - 0.25], np.float32)
        boards.append(board)
        node = g.node(f"LiquidBall {index:02}", ball_mesh, (x, LEVEL, z))
        dx, dz = path(index)
        channels.append((node, np.stack([x + dx, np.full_like(dx, LEVEL), z + dz], axis=1)))
    g.node("Liquids basins sand", g.mesh("Liquids basins sand", merged(sand), "sand"))
    g.node("Liquids basins basalt", g.mesh("Liquids basins basalt", merged(basalt), "basalt"))
    g.node("Liquids signs", g.mesh("Liquids signs", merged(boards), "labels"))
    g.animate(channels)
    out = os.path.join(folder, "liquids.glb")
    g.write(out)
    print(f"{out}: {len(LIQUIDS)} pools, {len(channels)} balls, {LOOP:g} s")


def manifest():
    """The manifest's part of the yard, placed with the file."""
    yx, _, yz = YARD
    lines = []
    for index, liquid in enumerate(LIQUIDS):
        x, z = pool_at(index)
        lines.append("[[water]]")
        lines.append(f'liquid = "{liquid}"')
        lines.append(f"centre = [{x + yx:.2f}, {LEVEL:.2f}, {z + yz:.2f}]")
        lines.append(f"size = [{POOL:.1f}, {POOL:.1f}]")
        if liquid in FLOWS:
            lines.append(f"flow = [{FLOWS[liquid][0]}, {FLOWS[liquid][1]}]")
        lines.append("reflect = false")
        lines.append("")
    print("\n".join(lines))


if __name__ == "__main__":
    if sys.argv[1:] == ["--manifest"]:
        manifest()
    elif len(sys.argv) == 2:
        make(sys.argv[1])
    else:
        print(__doc__)
        sys.exit(1)
