"""Makes the range: the half of the Proving Ground where things move.

    python scripts/range/make_range.py assets/packs/proving-ground/range.glb

Everything in the file is made here: the meshes, the five textures and one
animation of twelve seconds that repeats. Nothing is modelled by hand and
nothing comes from anywhere else. It needs numpy and Pillow, and writes the
same file every time.

What is in it, and why, is in docs/internal/range.md. Distances are metres, Y is up,
and the range is looked at from +Z towards -Z.
"""

import io
import json
import math
import struct
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont

# The animation: every moving thing comes back to where it began in this
# many seconds, so the clip repeats without a jump.
LOOP = 12.0
RATE = 60
TIMES = np.arange(int(LOOP * RATE) + 1, dtype=np.float32) / RATE

FLOAT, U8, U16, U32 = 5126, 5121, 5123, 5125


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


def moved(part, x=0.0, y=0.0, z=0.0):
    return geometry(part["p"] + np.array([x, y, z], np.float32), part["n"], part["t"], part["i"])


def turned(part, axis, degrees):
    """`part` turned about a coordinate axis through the origin."""
    c, s = math.cos(math.radians(degrees)), math.sin(math.radians(degrees))
    m = {
        "x": [[1, 0, 0], [0, c, -s], [0, s, c]],
        "y": [[c, 0, s], [0, 1, 0], [-s, 0, c]],
        "z": [[c, -s, 0], [s, c, 0], [0, 0, 1]],
    }[axis]
    m = np.array(m, np.float32)
    return geometry(part["p"] @ m.T, part["n"] @ m.T, part["t"], part["i"])


def box(sx, sy, sz, tile=None):
    """A box about the origin. Its UVs are 0 to 1 on each face, or metres
    over `tile` where a texture is to repeat."""
    h = np.array([sx, sy, sz], np.float32) / 2
    positions, normals, uvs, indices = [], [], [], []
    faces = [  # normal, across, up
        ((0, 0, 1), (1, 0, 0), (0, 1, 0)), ((0, 0, -1), (-1, 0, 0), (0, 1, 0)),
        ((1, 0, 0), (0, 0, -1), (0, 1, 0)), ((-1, 0, 0), (0, 0, 1), (0, 1, 0)),
        ((0, 1, 0), (1, 0, 0), (0, 0, -1)), ((0, -1, 0), (1, 0, 0), (0, 0, 1)),
    ]
    for normal, across, up in faces:
        n, a, u = (np.array(v, np.float32) for v in (normal, across, up))
        wide, high = float(abs(a) @ h) * 2, float(abs(u) @ h) * 2
        centre = n * h
        base = len(positions)
        for cx, cy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
            positions.append(centre + a * h * cx + u * h * cy)
            normals.append(n)
            s, t = (cx + 1) / 2, (1 - cy) / 2
            uvs.append((s * wide / tile, t * high / tile) if tile else (s, t))
        indices += [base, base + 1, base + 2, base, base + 2, base + 3]
    return geometry(positions, normals, uvs, indices)


def quad(wide, high, uv=(0.0, 0.0, 1.0, 1.0)):
    """A rectangle about the origin, facing +Z. `uv` is the texture's
    left, top, right, bottom."""
    w, h = wide / 2, high / 2
    u0, v0, u1, v1 = uv
    return geometry(
        [(-w, -h, 0), (w, -h, 0), (w, h, 0), (-w, h, 0)],
        [(0, 0, 1)] * 4,
        [(u0, v1), (u1, v1), (u1, v0), (u0, v0)],
        [0, 1, 2, 0, 2, 3],
    )


def disc(radius, sides=64, inner=0.0):
    """A disc facing +Z, or a ring where `inner` is its hole's radius. The
    whole texture is laid across it."""
    positions, uvs, indices = [], [], []
    for k in range(sides + 1):
        a = 2 * math.pi * k / sides
        for r in (inner, radius):
            x, y = r * math.cos(a), r * math.sin(a)
            positions.append((x, y, 0))
            uvs.append((0.5 + x / radius / 2, 0.5 - y / radius / 2))
    for k in range(sides):
        a, b, c, d = 2 * k, 2 * k + 1, 2 * k + 2, 2 * k + 3
        indices += [a, b, d, a, d, c]
    return geometry(positions, [(0, 0, 1)] * len(positions), uvs, indices)


def sphere(radius, sides=24, rings=12):
    positions, normals, uvs, indices = [], [], [], []
    for r in range(rings + 1):
        polar = math.pi * r / rings
        for s in range(sides + 1):
            around = 2 * math.pi * s / sides
            n = (math.sin(polar) * math.cos(around), math.cos(polar), math.sin(polar) * math.sin(around))
            normals.append(n)
            positions.append(tuple(radius * c for c in n))
            uvs.append((s / sides, r / rings))
    for r in range(rings):
        for s in range(sides):
            a = r * (sides + 1) + s
            b, c, d = a + 1, a + sides + 1, a + sides + 2
            indices += [a, b, d, a, d, c]
    return geometry(positions, normals, uvs, indices)


def octahedron(radius):
    tips = np.array([(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)], np.float32)
    faces = [(0, 2, 4), (2, 1, 4), (1, 3, 4), (3, 0, 4), (2, 0, 5), (1, 2, 5), (3, 1, 5), (0, 3, 5)]
    positions, normals, indices = [], [], []
    for a, b, c in faces:
        normal = tips[a] + tips[b] + tips[c]
        normal /= np.linalg.norm(normal)
        base = len(positions)
        positions += [tips[a] * radius, tips[b] * radius, tips[c] * radius]
        normals += [normal] * 3
        indices += [base, base + 1, base + 2]
    return geometry(positions, normals, [(0.5, 0.5)] * len(positions), indices)


# ---------------------------------------------------------------- textures

def font(size):
    return ImageFont.load_default(size=size)


def png(image):
    out = io.BytesIO()
    image.save(out, "PNG", optimize=True)
    return out.getvalue()


def chart_texture():
    """What a filter is judged on: a star, bars and checks down to one
    texel, thin lines at a slant, small writing, and flat colours."""
    size = 1024
    image = Image.new("RGB", (size, size), "white")
    draw = ImageDraw.Draw(image)
    # A Siemens star: 36 spokes that close to nothing at the middle.
    box_ = (40, 40, 480, 480)
    for k in range(36):
        draw.pieslice(box_, k * 10, k * 10 + 5, fill="black")
    # Bars, upright and lying, by their period in texels.
    x = 520
    for period in (2, 4, 6, 8, 12, 16):
        for column in range(x, x + 72, period):
            draw.rectangle((column, 40, column + period // 2 - 1, 240), fill="black")
        for row in range(280, 480, period):
            draw.rectangle((x, row, x + 71, row + period // 2 - 1), fill="black")
        x += 80
    pixels = np.array(image)
    # Checks of 1, 2, 4 and 8 texels.
    yy, xx = np.mgrid[0:200, 0:200]
    for k, cell in enumerate((1, 2, 4, 8)):
        check = (((xx // cell) + (yy // cell)) % 2 * 255).astype(np.uint8)
        pixels[520:720, 40 + k * 110:40 + k * 110 + 100] = check[:, :100, None]
    image = Image.fromarray(pixels)
    draw = ImageDraw.Draw(image)
    # Thin lines at a slant: one and two texels wide.
    for k in range(12):
        draw.line((40 + k * 18, 760, 140 + k * 18, 980), fill="black", width=1 + k % 2)
    # Writing, large to small.
    y = 520
    for points in (56, 40, 28, 20, 14, 10):
        draw.text((500, y), "The quick brown fox 0123456789", font=font(points), fill="black")
        y += int(points * 1.35)
    # Flat colours.
    colours = ["#d02020", "#20a030", "#2040d0", "#e0c020", "#20c0c0", "#c030c0", "#808080", "#202020"]
    for k, colour in enumerate(colours):
        draw.rectangle((300 + k * 88, 800, 300 + k * 88 + 80, 980), fill=colour)
    draw.rectangle((0, 0, size - 1, size - 1), outline="black", width=10)
    return png(image)


def grid_texture():
    """One metre of floor: a line round it, and finer ones every 10 cm."""
    size = 512
    image = Image.new("RGB", (size, size), (168, 168, 164))
    draw = ImageDraw.Draw(image)
    for k in range(1, 10):
        at = round(k * size / 10)
        draw.line((at, 0, at, size), fill=(140, 140, 136), width=1)
        draw.line((0, at, size, at), fill=(140, 140, 136), width=1)
    draw.rectangle((0, 0, size - 1, size - 1), outline=(60, 60, 60), width=4)
    return png(image)


def fence_texture():
    """Chain link: wire on nothing. One tile is two links across."""
    size = 256
    image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    wire = (150, 155, 160, 255)
    for k in range(-2, 4):
        draw.line((k * 128, 0, k * 128 + 256, 256), fill=wire, width=9)
        draw.line((k * 128 + 256, 0, k * 128, 256), fill=wire, width=9)
    return png(image)


def stripes_texture():
    size = 256
    image = Image.new("RGB", (size, size), "white")
    draw = ImageDraw.Draw(image)
    for k in range(-8, 16, 2):
        draw.polygon([(k * 32, 0), (k * 32 + 32, 0), (k * 32 + 32 + 256, 256), (k * 32 + 256, 256)],
                     fill=(200, 30, 30))
    return png(image)


def labels_texture(texts):
    """The signs, one to a row. Returns the picture and, for each text, its
    left, top, right, bottom in the texture and its width over its height."""
    size, row = 1024, 64
    image = Image.new("RGB", (size, size), "white")
    draw = ImageDraw.Draw(image)
    face = font(44)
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
            "asset": {"version": "2.0", "generator": "bevy-render-targets scripts/range/make_range.py"},
            "extensionsUsed": ["KHR_materials_emissive_strength"],
            "scene": 0, "scenes": [{"name": "Range", "nodes": []}],
            "nodes": [], "meshes": [], "materials": [], "textures": [], "images": [],
            "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}],
            "accessors": [], "bufferViews": [], "animations": [], "skins": [],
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
        accessor = {
            "bufferView": self.view(array.tobytes(), target),
            "componentType": component, "count": len(array), "type": kind,
        }
        if bounds:
            flat = array.reshape(len(array), -1)
            accessor["min"] = [float(v) for v in flat.min(axis=0)]
            accessor["max"] = [float(v) for v in flat.max(axis=0)]
        self.doc["accessors"].append(accessor)
        return len(self.doc["accessors"]) - 1

    def texture(self, data):
        self.doc["images"].append({"bufferView": self.view(data), "mimeType": "image/png"})
        self.doc["textures"].append({"sampler": 0, "source": len(self.doc["images"]) - 1})
        return len(self.doc["textures"]) - 1

    def material(self, name, colour=(1, 1, 1, 1), texture=None, rough=0.8, metal=0.0, alpha=None,
                 two_sided=False, glow=None, nits=1.0):
        pbr = {"baseColorFactor": list(colour), "roughnessFactor": rough, "metallicFactor": metal}
        if texture is not None:
            pbr["baseColorTexture"] = {"index": texture}
        material = {"name": name, "pbrMetallicRoughness": pbr, "doubleSided": two_sided}
        if alpha == "mask":
            material |= {"alphaMode": "MASK", "alphaCutoff": 0.5}
        elif alpha == "blend":
            material["alphaMode"] = "BLEND"
        if glow:
            material["emissiveFactor"] = list(glow)
            material["extensions"] = {"KHR_materials_emissive_strength": {"emissiveStrength": nits}}
        self.doc["materials"].append(material)
        self.material_of[name] = len(self.doc["materials"]) - 1

    def mesh(self, name, parts, skin=None):
        """`parts`: (geometry, material name) pairs. `skin`: (joints, weights)
        for the first part."""
        primitives = []
        for part, material in parts:
            attributes = {
                "POSITION": self.accessor(part["p"], "VEC3", target=34962, bounds=True),
                "NORMAL": self.accessor(part["n"], "VEC3", target=34962),
                "TEXCOORD_0": self.accessor(part["t"], "VEC2", target=34962),
            }
            if skin:
                attributes["JOINTS_0"] = self.accessor(skin[0], "VEC4", U16, target=34962)
                attributes["WEIGHTS_0"] = self.accessor(skin[1], "VEC4", target=34962)
            primitives.append({
                "attributes": attributes,
                "indices": self.accessor(part["i"], "SCALAR", U32, target=34963),
                "material": self.material_of[material],
            })
        self.doc["meshes"].append({"name": name, "primitives": primitives})
        return len(self.doc["meshes"]) - 1

    def node(self, name, mesh=None, at=None, parent=None, **more):
        node = {"name": name} | more
        if mesh is not None:
            node["mesh"] = mesh
        if at is not None:
            node["translation"] = [float(v) for v in at]
        self.doc["nodes"].append(node)
        index = len(self.doc["nodes"]) - 1
        if parent is None:
            self.doc["scenes"][0]["nodes"].append(index)
        else:
            self.doc["nodes"][parent].setdefault("children", []).append(index)
        return index

    def animate(self, channels):
        """One clip. `channels`: (node, "translation" or "rotation", an
        array with a row for every one of TIMES)."""
        time = self.accessor(TIMES, "SCALAR", bounds=True)
        samplers, targets = [], []
        for node, path, values in channels:
            values = np.asarray(values, np.float32)
            assert len(values) == len(TIMES), (node, path, values.shape)
            samplers.append({"input": time, "interpolation": "LINEAR",
                             "output": self.accessor(values, "VEC4" if path == "rotation" else "VEC3")})
            targets.append({"sampler": len(samplers) - 1, "target": {"node": node, "path": path}})
        self.doc["animations"].append({"name": "range", "samplers": samplers, "channels": targets})

    def write(self, path):
        doc = {key: value for key, value in self.doc.items() if value != []}
        while len(self.bin) % 4:
            self.bin.append(0)
        doc["buffers"] = [{"byteLength": len(self.bin)}]
        text = json.dumps(doc, separators=(",", ":")).encode()
        text += b" " * (-len(text) % 4)
        total = 12 + 8 + len(text) + 8 + len(self.bin)
        with open(path, "wb") as out:
            out.write(struct.pack("<4sII", b"glTF", 2, total))
            out.write(struct.pack("<I4s", len(text), b"JSON") + text)
            out.write(struct.pack("<I4s", len(self.bin), b"BIN\0") + bytes(self.bin))
        return total


# ----------------------------------------------------------------- motion

def there_and_back(one_way, start, end):
    """From `start` to `end` in `one_way` seconds and back, at one speed,
    turning at once: the hardest thing to follow."""
    phase = (TIMES / one_way) % 2.0
    share = np.where(phase < 1.0, phase, 2.0 - phase)
    return start + (end - start) * share


def along_x(values, y=0.0, z=0.0):
    return np.stack([values, np.full_like(values, y), np.full_like(values, z)], axis=1)


def about(axis, angles):
    """Quaternions (x, y, z, w) for turns of `angles` radians about an axis."""
    out = np.zeros((len(angles), 4), np.float32)
    out[:, "xyz".index(axis)] = np.sin(angles / 2)
    out[:, 3] = np.cos(angles / 2)
    return out


# ------------------------------------------------------------------ scene

SIGNS = [
    "1 m/s", "4 m/s", "16 m/s", "chain link", "posts 50 20 10 5 2 mm", "wires 20 10 5 2 1 mm",
    "fan 2 turns a second", "wheel, a turn in 4 s", "disc, a turn a second", "pendulum",
    "lights in the dark", "glass 2 m/s", "sparks", "flag", "chart", "bevy-render-targets: the range",
]


def build():
    g = Gltf()
    chart, grid, fence, stripes = (g.texture(make()) for make in
                                   (chart_texture, grid_texture, fence_texture, stripes_texture))
    labels_png, label_at = labels_texture(SIGNS)
    labels = g.texture(labels_png)

    g.material("floor", texture=grid, rough=0.85)
    g.material("wall", colour=(0.72, 0.72, 0.70, 1), rough=0.9)
    g.material("chart", texture=chart, rough=0.6)
    g.material("labels", texture=labels, rough=0.7)
    g.material("fence", texture=fence, rough=0.5, metal=0.6, alpha="mask", two_sided=True)
    g.material("steel", colour=(0.05, 0.05, 0.055, 1), rough=0.45, metal=0.8)
    g.material("red", colour=(0.75, 0.06, 0.05, 1), rough=0.5)
    g.material("blue", colour=(0.05, 0.16, 0.6, 1), rough=0.5)
    g.material("yellow", colour=(0.85, 0.65, 0.05, 1), rough=0.5)
    g.material("white", colour=(0.9, 0.9, 0.9, 1), rough=0.6)
    g.material("black", colour=(0.012, 0.012, 0.012, 1), rough=1.0)
    g.material("light", colour=(0, 0, 0, 1), glow=(1.0, 0.96, 0.9), nits=30000.0)
    g.material("spark", colour=(1.0, 0.5, 0.1, 0.85), alpha="blend", glow=(1.0, 0.45, 0.1), nits=40000.0)
    g.material("glass", colour=(0.55, 0.8, 0.9, 0.3), rough=0.05, alpha="blend", two_sided=True)
    g.material("flag", texture=stripes, rough=0.8, two_sided=True)

    def sign(text, x, y, z, high=0.28):
        uv, aspect = label_at[text]
        return moved(quad(high * aspect, high, uv), x, y, z)

    still = {name: [] for name in g.material_of}
    channels = []

    # The ground and the wall behind everything.
    still["floor"].append(moved(box(48, 0.2, 28, tile=1.0), y=-0.1))
    still["wall"].append(moved(box(48, 6, 0.3), y=3, z=-14.15))
    still["labels"].append(sign("bevy-render-targets: the range", 0, 5.5, -13.98, high=0.5))

    # ---- Carts: a chart carried across the view at three speeds.
    cart = g.mesh("Cart", [
        (moved(box(1.6, 0.5, 0.8), y=0.35), "blue"),
        (merged([moved(box(0.08, 0.5, 0.08), -0.6, 0.85), moved(box(0.08, 0.5, 0.08), 0.6, 0.85),
                 moved(box(1.5, 1.5, 0.04), y=1.85, z=-0.03)]), "white"),
        (moved(quad(1.4, 1.4), y=1.85, z=0.0), "chart"),
    ])
    for name, speed_sign, one_way, start, end, z in (
        ("Cart 1 m/s", "1 m/s", 6.0, -3.0, 3.0, -3.5),
        ("Cart 4 m/s", "4 m/s", 3.0, -9.0, 3.0, -5.5),
        ("Cart 16 m/s", "16 m/s", 1.5, -12.0, 12.0, -8.0),
    ):
        node = g.node(name, cart, at=(start, 0, z))
        plate = g.mesh(f"{name} sign", [(sign(speed_sign, 0, 0.35, 0.41, high=0.3), "labels")])
        g.node(f"{name} sign", plate, parent=node)
        channels.append((node, "translation", along_x(there_and_back(one_way, start, end), z=z)))

    # ---- A chain-link fence and thin posts, in front of the carts.
    still["fence"].append(moved(quad(7.0, 2.4, (0, 0, 35.0, 12.0)), -8.5, 1.2, -2.0))
    for x in (-12.0, -5.0):
        still["steel"].append(moved(box(0.06, 2.5, 0.06), x, 1.25, -2.0))
    still["steel"].append(moved(box(7.06, 0.06, 0.06), -8.5, 2.43, -2.0))
    still["labels"].append(sign("chain link", -8.5, 0.16, -1.9))
    for k, millimetres in enumerate((50, 20, 10, 5, 2)):
        wide = millimetres / 1000
        still["steel"].append(moved(box(wide, 3.0, wide), 5.0 + k, 1.5, -2.0))
    still["labels"].append(sign("posts 50 20 10 5 2 mm", 7.0, 0.16, -1.9))

    # ---- Wires against the sky, between two masts.
    for x in (-22.0, 12.0):
        still["steel"].append(moved(box(0.15, 8.0, 0.15), x, 4.0, -11.0))
    for k, millimetres in enumerate((20, 10, 5, 2, 1)):
        wide = millimetres / 1000
        still["steel"].append(moved(box(34.0, wide, wide), -5.0, 6.4 + 0.3 * k, -11.0))
    still["labels"].append(sign("wires 20 10 5 2 1 mm", -5.0, 5.0, -13.98))

    # ---- On the wall: a chart that is still, and three things that turn.
    still["chart"].append(moved(quad(3.0, 3.0), -18.0, 2.4, -13.98))
    still["labels"].append(sign("chart", -18.0, 0.55, -13.98))
    blades = [turned(moved(box(1.0, 0.26, 0.02), x=0.62), "z", 60 * k) for k in range(6)]
    fan = g.mesh("Fan", [
        (merged(blades[1:]), "white"), (blades[0], "red"),
        (turned(disc(0.16, 24), "x", 0), "steel"),
    ])
    spokes = [turned(moved(box(1.1, 0.012, 0.012), x=0.6), "z", 15 * k) for k in range(24)]
    wheel = g.mesh("Wheel", [(merged(spokes + [disc(1.2, 96, inner=1.12), disc(0.1, 24)]), "steel")])
    plate = g.mesh("Disc", [(disc(1.2, 96), "chart")])
    for name, mesh, x, turns, text in (
        ("Fan", fan, -7.6, 2.0, "fan 2 turns a second"),
        ("Wheel", wheel, -4.0, 0.25, "wheel, a turn in 4 s"),
        ("Disc", plate, -0.4, 1.0, "disc, a turn a second"),
    ):
        node = g.node(name, mesh, at=(x, 2.4, -13.9))
        channels.append((node, "rotation", about("z", -2 * math.pi * turns * TIMES)))
        still["labels"].append(sign(text, x, 0.55, -13.98))

    # ---- A pendulum on a thin rod.
    still["steel"].append(moved(box(0.1, 0.1, 2.0), 8.0, 5.5, -13.0))
    pendulum = g.mesh("Pendulum", [
        (moved(box(0.012, 3.2, 0.012), y=-1.6), "steel"), (moved(sphere(0.18), y=-3.2), "yellow"),
    ])
    node = g.node("Pendulum", pendulum, at=(8.0, 5.5, -12.2))
    channels.append((node, "rotation", about("z", math.radians(35) * np.sin(2 * math.pi * TIMES / 3.0))))
    still["labels"].append(sign("pendulum", 8.0, 0.55, -13.98))

    # ---- A dark box with lights moving in it.
    bx, bz = 18.0, -10.9
    still["black"] += [
        moved(box(8.0, 0.2, 6.0), bx, 4.1, bz), moved(box(8.0, 4.0, 0.2), bx, 2.0, bz - 2.9),
        moved(box(0.2, 4.0, 6.0), bx - 3.9, 2.0, bz), moved(box(0.2, 4.0, 6.0), bx + 3.9, 2.0, bz),
        moved(box(7.6, 0.02, 5.6), bx, 0.011, bz),
    ]
    still["labels"].append(sign("lights in the dark", bx, 4.45, bz + 3.01))
    bar = g.mesh("Light bar", [(box(0.05, 1.6, 0.05), "light")])
    node = g.node("Light bar", bar, at=(bx - 3.0, 1.6, bz - 1.0))
    channels.append((node, "translation", along_x(there_and_back(2.0, bx - 3.0, bx + 3.0), 1.6, bz - 1.0)))
    dot = g.mesh("Light dot", [(sphere(0.03, 12, 6), "light")])
    for k in range(5):
        angle = 2 * math.pi * (0.5 * TIMES + k / 5)
        path = np.stack([bx + np.cos(angle), 2.9 + 0.8 * np.sin(angle), np.full_like(angle, bz + 1.0)], axis=1)
        node = g.node(f"Light dot {k + 1}", dot, at=path[0])
        channels.append((node, "translation", path))

    # ---- Glass that slides across a chart, and sparks: neither is in the
    # depth buffer, so neither has a motion vector.
    gx, gz = -18.0, 1.0
    still["white"].append(moved(box(1.7, 1.7, 0.06), gx, 1.35, gz - 0.04))
    still["steel"].append(moved(box(0.1, 0.5, 0.1), gx, 0.25, gz - 0.04))
    still["chart"].append(moved(quad(1.6, 1.6), gx, 1.35, gz))
    still["labels"].append(sign("glass 2 m/s", gx, 0.16, gz + 0.9))
    pane = g.mesh("Glass", [(box(1.8, 2.0, 0.012), "glass"),
                            (merged([moved(box(1.8, 0.05, 0.05), y=-1.0), moved(box(1.8, 0.05, 0.05), y=1.0)]), "steel")])
    node = g.node("Glass", pane, at=(gx - 2.0, 1.1, gz + 0.6))
    channels.append((node, "translation", along_x(there_and_back(2.0, gx - 2.0, gx + 2.0), 1.1, gz + 0.6)))

    sx, sz = -12.5, 3.0
    still["steel"].append(moved(box(0.2, 0.2, 0.2), sx, 0.1, sz))
    still["labels"].append(sign("sparks", sx, 0.16, sz + 0.6))
    spark = g.mesh("Spark", [(octahedron(0.025), "spark")])
    random = np.random.default_rng(20261212)
    every = 2.0
    for k in range(96):
        up = random.uniform(5.0, 7.5)
        around = random.uniform(0, 2 * math.pi)
        out = random.uniform(0.1, 1.4)
        since = (TIMES + every * k / 96) % every
        flying = since < 2 * up / 9.8
        path = np.stack([
            sx + np.where(flying, out * math.cos(around) * since, 0.0),
            np.where(flying, 0.2 + up * since - 4.9 * since * since, -0.6),
            sz + np.where(flying, out * math.sin(around) * since, 0.0),
        ], axis=1)
        node = g.node(f"Spark {k + 1}", spark, at=path[0])
        channels.append((node, "translation", path))

    # ---- A flag: a skinned strip on eight joints.
    fx, fy, fz = 16.0, 2.6, 2.0
    still["steel"].append(moved(box(0.07, 4.0, 0.07), fx - 0.04, 2.0, fz))
    still["labels"].append(sign("flag", fx + 1.0, 0.16, fz + 0.4))
    long, high, joints_n, across, up = 2.4, 1.2, 8, 24, 8
    positions, normals, uvs, indices, joints, weights = [], [], [], [], [], []
    for row in range(up + 1):
        for column in range(across + 1):
            along = column / across
            positions.append((fx + along * long, fy + high * row / up, fz))
            normals.append((0, 0, 1))
            uvs.append((along * 2, 1 - row / up))
            at = along * joints_n
            first = min(int(at), joints_n - 1)
            share = at - first
            second = min(first + 1, joints_n - 1)
            joints.append((first, second, 0, 0))
            weights.append((1 - share, share, 0, 0) if second != first else (1, 0, 0, 0))
    for row in range(up):
        for column in range(across):
            a = row * (across + 1) + column
            b, c, d = a + 1, a + across + 1, a + across + 2
            indices += [a, b, d, a, d, c]
    cloth = g.mesh("Flag", [(geometry(positions, normals, uvs, indices), "flag")],
                   skin=(np.array(joints, np.uint16), np.array(weights, np.float32)))
    bones, parent, inverse = [], None, []
    for k in range(joints_n):
        at = (fx, fy, fz) if k == 0 else (long / joints_n, 0, 0)
        parent = g.node(f"Flag joint {k + 1}", at=at, parent=parent)
        bones.append(parent)
        bind = np.identity(4, np.float32)
        bind[3, :3] = (-(fx + k * long / joints_n), -fy, -fz)  # column-major: the translation
        inverse.append(bind)
        wave = math.radians(4 + 2.2 * k) * np.sin(2 * math.pi * (TIMES / 1.5 - k / joints_n))
        channels.append((parent, "rotation", about("y", wave)))
    g.doc["skins"].append({"name": "Flag", "joints": bones, "skeleton": bones[0],
                           "inverseBindMatrices": g.accessor(np.array(inverse), "MAT4")})
    g.node("Flag", cloth, skin=0)

    # Everything that stands still, a mesh with a part for each material.
    parts = [(merged(geoms), name) for name, geoms in still.items() if geoms]
    g.node("Range", g.mesh("Range", parts))
    g.animate(channels)
    return g


if __name__ == "__main__":
    path = sys.argv[1] if len(sys.argv) > 1 else "range.glb"
    built = build()
    size = built.write(path)
    doc = built.doc
    triangles = sum(doc["accessors"][p["indices"]]["count"] // 3 for m in doc["meshes"] for p in m["primitives"])
    print(f"{path}: {size} bytes, {len(doc['nodes'])} nodes, {len(doc['meshes'])} meshes, "
          f"{triangles} triangles in them, {len(doc['animations'][0]['channels'])} channels of {LOOP:g} s")
