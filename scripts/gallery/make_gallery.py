"""Makes the gallery: the half of the Proving Ground that shows surfaces.

    python scripts/gallery/make_gallery.py assets/packs/proving-ground

It writes, into that folder, gallery.glb, textures/cobbles_height.png and
the four pictures in decals/. Everything in them is made here: the meshes
and the textures. Nothing is modelled by hand and nothing comes from
anywhere else. It needs numpy and Pillow, and writes the same files every
time.

The scene file has no lights, no decals and no height map in it: a glTF
file cannot say them, or Bevy does not read them from one. They are in the
pack's manifest (assets/packs/proving-ground/pack.toml), which places them
by the numbers under "The layout" below, moved with the whole gallery: 36 m
to the right of the range and 8 m back. Change one and change the other.

Distances are metres, Y is up, and the gallery is looked at from +Z towards
-Z, as the range is.
"""

import io
import json
import math
import os
import struct
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

FLOAT, U32 = 5126, 5125


# ---------------------------------------------------------------- geometry

def geometry(positions, normals, uvs, tangents, indices):
    """A piece of mesh. Every piece has tangents (x, y, z and a sign, as
    glTF has them): brushed metal, a normal map and a height map all need
    them."""
    return {
        "p": np.asarray(positions, np.float32).reshape(-1, 3),
        "n": np.asarray(normals, np.float32).reshape(-1, 3),
        "t": np.asarray(uvs, np.float32).reshape(-1, 2),
        "g": np.asarray(tangents, np.float32).reshape(-1, 4),
        "i": np.asarray(indices, np.uint32).reshape(-1),
    }


def merged(parts):
    positions, normals, uvs, tangents, indices, base = [], [], [], [], [], 0
    for part in parts:
        positions.append(part["p"])
        normals.append(part["n"])
        uvs.append(part["t"])
        tangents.append(part["g"])
        indices.append(part["i"] + base)
        base += len(part["p"])
    return geometry(np.concatenate(positions), np.concatenate(normals), np.concatenate(uvs),
                    np.concatenate(tangents), np.concatenate(indices))


def moved(part, x=0.0, y=0.0, z=0.0):
    return geometry(part["p"] + np.array([x, y, z], np.float32), part["n"], part["t"], part["g"], part["i"])


def turned(part, axis, degrees):
    """`part` turned about a coordinate axis through the origin."""
    c, s = math.cos(math.radians(degrees)), math.sin(math.radians(degrees))
    m = {
        "x": [[1, 0, 0], [0, c, -s], [0, s, c]],
        "y": [[c, 0, s], [0, 1, 0], [-s, 0, c]],
        "z": [[c, -s, 0], [s, c, 0], [0, 0, 1]],
    }[axis]
    m = np.array(m, np.float32)
    tangents = np.concatenate([part["g"][:, :3] @ m.T, part["g"][:, 3:]], axis=1)
    return geometry(part["p"] @ m.T, part["n"] @ m.T, part["t"], tangents, part["i"])


def box(sx, sy, sz, tile=None):
    """A box about the origin. Its UVs are 0 to 1 on each face, or metres
    over `tile` where a texture is to repeat."""
    h = np.array([sx, sy, sz], np.float32) / 2
    positions, normals, uvs, tangents, indices = [], [], [], [], []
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
            tangents.append((*across, 1.0))
            s, t = (cx + 1) / 2, (1 - cy) / 2
            uvs.append((s * wide / tile, t * high / tile) if tile else (s, t))
        indices += [base, base + 1, base + 2, base, base + 2, base + 3]
    return geometry(positions, normals, uvs, tangents, indices)


def quad(wide, high, uv=(0.0, 0.0, 1.0, 1.0)):
    """A rectangle about the origin, facing +Z. `uv` is the texture's
    left, top, right, bottom."""
    w, h = wide / 2, high / 2
    u0, v0, u1, v1 = uv
    return geometry(
        [(-w, -h, 0), (w, -h, 0), (w, h, 0), (-w, h, 0)],
        [(0, 0, 1)] * 4,
        [(u0, v1), (u1, v1), (u1, v0), (u0, v0)],
        [(1, 0, 0, 1)] * 4,
        [0, 1, 2, 0, 2, 3],
    )


def lying(wide, deep, uv=(0.0, 0.0, 1.0, 1.0)):
    """A rectangle about the origin, facing up. The top of its texture is
    its far side."""
    return turned(quad(wide, deep, uv), "x", -90)


def sphere(radius, sides=48, rings=24):
    """A ball with its poles up and down. Its tangents run round it, the
    way a lathe would brush it."""
    positions, normals, uvs, tangents, indices = [], [], [], [], []
    for r in range(rings + 1):
        polar = math.pi * r / rings
        for s in range(sides + 1):
            around = 2 * math.pi * s / sides
            n = (math.sin(polar) * math.cos(around), math.cos(polar), -math.sin(polar) * math.sin(around))
            normals.append(n)
            positions.append(tuple(radius * c for c in n))
            tangents.append((-math.sin(around), 0.0, -math.cos(around), 1.0))
            uvs.append((s / sides, r / rings))
    for r in range(rings):
        for s in range(sides):
            a = r * (sides + 1) + s
            b, c, d = a + 1, a + sides + 1, a + sides + 2
            if r > 0:  # at the top pole a and b are one point
                indices += [a, d, b]
            if r < rings - 1:  # and at the bottom one, c and d
                indices += [a, c, d]
    return geometry(positions, normals, uvs, tangents, indices)


# ---------------------------------------------------------------- textures

def font(size):
    return ImageFont.load_default(size=size)


def png(image):
    out = io.BytesIO()
    image.save(out, "PNG", optimize=True)
    return out.getvalue()


def chart_texture():
    """The Range's chart: a star, bars and checks down to one texel, thin
    lines at a slant, small writing, and flat colours. Here it is what is
    seen through glass, a fence and blended panes."""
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


def labels_texture(texts):
    """The signs, one to a row. Returns the picture and, for each text, its
    left, top, right, bottom in the texture and its width over its height."""
    size, row = 1024, 64
    image = Image.new("RGB", (size, size), "white")
    draw = ImageDraw.Draw(image)
    face = font(44)
    where = {}
    assert len(texts) * row <= size, "too many signs for one texture"
    for k, text in enumerate(texts):
        wide = int(draw.textlength(text, font=face)) + 24
        assert wide <= size, f"the sign {text!r} is too long"
        draw.text((12, k * row + 6), text, font=face, fill="black")
        where[text] = ((0, k * row / size, wide / size, (k + 1) * row / size), wide / row)
    return png(image), where


def noise(size, knots, random):
    """Smooth noise from 0 to 1 that tiles: `knots` random values across,
    eased from one to the next."""
    values = random.uniform(0.0, 1.0, (knots, knots))
    at = (np.arange(size) + 0.5) * knots / size
    low = np.floor(at).astype(int)
    share = at - low
    share = share * share * (3 - 2 * share)
    a, b = low % knots, (low + 1) % knots
    across, down = share[None, :], share[:, None]
    top = values[np.ix_(a, a)] * (1 - across) + values[np.ix_(a, b)] * across
    bottom = values[np.ix_(b, a)] * (1 - across) + values[np.ix_(b, b)] * across
    return top * (1 - down) + bottom * down


# How deep the cobbles' joints are, as a share of the texture's width. One
# texture is a metre of slab, so this is 3 cm. The normal map is made with
# it, and the manifest's `parallax_depth` has to be the same number.
COBBLE_DEPTH = 0.03


def cobbles_textures():
    """Cobbles: their colour, their normals and their height, which tile.
    Eight stones across, each the cell of a point (a Voronoi cell), rounded
    down to the joint between it and the next. The normals are the slope of
    the height, so the two agree. Returns three PNGs."""
    size, cells = 512, 8
    random = np.random.default_rng(20261212)
    spot = random.uniform(0.2, 0.8, (cells, cells, 2))    # where each stone's point is in its square
    level = random.uniform(0.8, 1.0, (cells, cells))      # how high each stone stands
    shade = random.uniform(0.34, 0.56, (cells, cells))    # how light it is
    warmth = random.uniform(-0.02, 0.02, (cells, cells))
    yy, xx = np.mgrid[0:size, 0:size]
    px, py = (xx + 0.5) * cells / size, (yy + 0.5) * cells / size
    ix, iy = np.floor(px).astype(int), np.floor(py).astype(int)

    # For every texel: the nearest point, the next nearest, and whose stone it is.
    d1 = np.full(px.shape, np.inf)
    d2 = np.full(px.shape, np.inf)
    p1x, p1y, p2x, p2y = (np.zeros(px.shape) for _ in range(4))
    stone_x, stone_y = np.zeros(px.shape, int), np.zeros(px.shape, int)
    for dy in (-1, 0, 1):
        for dx in (-1, 0, 1):
            cx, cy = ix + dx, iy + dy
            qx = cx + spot[cy % cells, cx % cells, 0]
            qy = cy + spot[cy % cells, cx % cells, 1]
            d = (px - qx) ** 2 + (py - qy) ** 2
            nearest = d < d1
            second = ~nearest & (d < d2)
            d2 = np.where(nearest, d1, np.where(second, d, d2))
            p2x = np.where(nearest, p1x, np.where(second, qx, p2x))
            p2y = np.where(nearest, p1y, np.where(second, qy, p2y))
            d1 = np.where(nearest, d, d1)
            p1x, p1y = np.where(nearest, qx, p1x), np.where(nearest, qy, p1y)
            stone_x, stone_y = np.where(nearest, cx % cells, stone_x), np.where(nearest, cy % cells, stone_y)
    # How far the texel is from the joint between those two stones, in squares.
    edge = (d2 - d1) / (2 * np.sqrt((p2x - p1x) ** 2 + (p2y - p1y) ** 2))

    joint, rounding = 0.06, 0.16  # half a joint's width, and how far in a stone is rounded
    rise = np.clip((edge - joint) / rounding, 0, 1)
    dome = rise * (2 - rise)
    bumps = noise(size, 32, random)
    grit = noise(size, 128, random)
    height = np.clip(dome * (level[stone_y, stone_x] - 0.12 * bumps) + (1 - dome) * 0.06 * grit, 0, 1)

    # Colour: a grey of its own for each stone, dark mortar, darker where it is deep.
    is_stone = np.clip((edge - joint * 0.5) / 0.03, 0, 1)[..., None]
    grey = shade[stone_y, stone_x] + 0.07 * (noise(size, 64, random) - 0.5) + 0.04 * (grit - 0.5)
    warm = warmth[stone_y, stone_x]
    stone = np.stack([grey + warm, grey, grey - warm], axis=-1)
    mortar = np.array([0.20, 0.18, 0.16]) + 0.05 * (grit[..., None] - 0.5)
    colour = (mortar * (1 - is_stone) + stone * is_stone) * (0.55 + 0.45 * height[..., None])
    colour = np.round(np.clip(colour, 0, 1) * 255).astype(np.uint8)

    # Normals: the slope of the height, a texel either side, round the edges.
    # Red is to the right, green is up the picture, as glTF has them.
    slope = size * COBBLE_DEPTH / 2
    right = (np.roll(height, -1, axis=1) - np.roll(height, 1, axis=1)) * slope
    down = (np.roll(height, -1, axis=0) - np.roll(height, 1, axis=0)) * slope
    normal = np.stack([-right, down, np.ones_like(height)], axis=-1)
    normal /= np.sqrt((normal ** 2).sum(axis=-1, keepdims=True))
    normal = np.round((normal * 0.5 + 0.5) * 255).astype(np.uint8)

    high = np.round(height * 255).astype(np.uint8)
    return png(Image.fromarray(colour, "RGB")), png(Image.fromarray(normal, "RGB")), png(Image.fromarray(high, "L"))


# ------------------------------------------------------------------ decals

DECAL = 512


def drawn(draw_it, blur=0):
    """A shape drawn four times too large, blurred by `blur` of those
    pixels, and brought down, so that its edge is smooth. Returns how much
    of each pixel it covers, 0 to 1."""
    big = Image.new("L", (DECAL * 4, DECAL * 4), 0)
    draw_it(ImageDraw.Draw(big))
    if blur:
        big = big.filter(ImageFilter.GaussianBlur(blur))
    return np.asarray(big.resize((DECAL, DECAL), Image.BOX), np.float64) / 255


def decal(colour, alpha):
    """A decal's picture: one colour all over, so that no edge has a dark
    fringe, and `alpha` saying where the mark is. Nothing of it may touch
    the picture's edge."""
    alpha = np.round(np.clip(alpha, 0, 1) * 255).astype(np.uint8)
    assert not (alpha[0].any() or alpha[-1].any() or alpha[:, 0].any() or alpha[:, -1].any()), "a decal runs off its picture"
    pixels = np.empty((DECAL, DECAL, 4), np.uint8)
    pixels[..., :3] = colour
    pixels[..., 3] = alpha
    return png(Image.fromarray(pixels, "RGBA"))


def arrow_decal():
    """A painted arrow pointing right, worn in patches."""
    def shape(draw):
        draw.rectangle((260, 880, 1260, 1168), fill=255)
        draw.polygon([(1160, 560), (1800, 1024), (1160, 1488)], fill=255)
    random = np.random.default_rng(1)
    wear = 0.6 * noise(DECAL, 128, random) + 0.4 * noise(DECAL, 24, random)
    wear = np.clip((wear - 0.3) / 0.12, 0, 1)
    return decal((236, 190, 34), drawn(shape, blur=3) * (0.3 + 0.7 * wear) * 0.95)


def number_decal():
    """"07" as a stencil leaves it: each figure cut through by the bridge
    that held its middle in, and soft at the edge as sprayed paint is."""
    face = font(1150)

    def shape(draw):
        left, top, right, bottom = draw.textbbox((0, 0), "07", font=face)
        x, y = (DECAL * 4 - (right - left)) // 2 - left, (DECAL * 4 - (bottom - top)) // 2 - top
        assert left + x > 80 and right + x < DECAL * 4 - 80, "the number does not fit"
        draw.text((x, y), "07", font=face, fill=255)
        for figure, before in (("0", ""), ("7", "0")):
            start = x + draw.textlength(before, font=face)
            l, t, r, b = draw.textbbox((start, y), figure, font=face)
            middle = (l + r) // 2
            draw.rectangle((middle - 20, t - 10, middle + 20, b + 10), fill=0)
    random = np.random.default_rng(2)
    return decal((34, 44, 78), drawn(shape, blur=5) * (0.82 + 0.13 * noise(DECAL, 96, random)))


def stain_decal():
    """A dark stain: a few blots run together, fading out at the edge."""
    random = np.random.default_rng(3)
    v, u = (np.mgrid[0:DECAL, 0:DECAL] + 0.5) / DECAL
    field = np.zeros((DECAL, DECAL))
    for _ in range(10):
        cx, cy = random.uniform(0.3, 0.7, 2)
        radius = random.uniform(0.1, 0.22)
        field += np.clip(1 - ((u - cx) ** 2 + (v - cy) ** 2) / radius ** 2, 0, 1) ** 3
    share = np.clip((field - 0.1) / 0.9, 0, 1)
    share = share * share * (3 - 2 * share)
    mottle = (noise(DECAL, 13, random) + noise(DECAL, 29, random) + noise(DECAL, 61, random)) / 3
    return decal((46, 33, 21), share * (0.5 + 0.4 * mottle))


def crack_decal():
    """A crack from the top down, with branches, thinner as it goes."""
    random = np.random.default_rng(4)
    big = DECAL * 4
    strokes = []

    def run(x, y, heading, wide, steps):
        for _ in range(steps):
            heading = 0.75 * heading + 0.25 * math.pi / 2 + random.uniform(-0.55, 0.55)
            length = random.uniform(40, 90)
            to_x, to_y = x + length * math.cos(heading), y + length * math.sin(heading)
            if not (160 < to_x < big - 160 and 160 < to_y < big - 160):
                return
            strokes.append((x, y, to_x, to_y, wide))
            if wide > 5 and random.uniform() < 0.3:
                side = 1 if random.uniform() < 0.5 else -1
                run(to_x, to_y, heading + side * random.uniform(0.6, 1.1), wide * 0.55, steps // 2)
            x, y, wide = to_x, to_y, max(wide * 0.94, 3.0)

    run(big * 0.47, 180.0, math.pi / 2, 18.0, 34)

    def shape(draw):
        for x, y, to_x, to_y, wide in strokes:
            draw.line((x, y, to_x, to_y), fill=255, width=round(wide))
            half = wide / 2
            draw.ellipse((to_x - half, to_y - half, to_x + half, to_y + half), fill=255)
    return decal((22, 20, 18), drawn(shape, blur=2) * 0.92)


# ------------------------------------------------------------------- glTF

class Gltf:
    def __init__(self):
        self.bin = bytearray()
        self.doc = {
            "asset": {"version": "2.0", "generator": "bevy-render-targets scripts/gallery/make_gallery.py"},
            "extensionsUsed": [],
            "scene": 0, "scenes": [{"name": "Gallery", "nodes": []}],
            "nodes": [], "meshes": [], "materials": [], "textures": [], "images": [],
            "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}],
            "accessors": [], "bufferViews": [],
        }
        self.material_of = {}
        self.stored = {}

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
                 two_sided=False, glow=None, nits=1.0, normal=None, more=None):
        """`more`: the material's extensions, by their glTF names."""
        pbr = {"baseColorFactor": list(colour), "roughnessFactor": rough, "metallicFactor": metal}
        if texture is not None:
            pbr["baseColorTexture"] = {"index": texture}
        material = {"name": name, "pbrMetallicRoughness": pbr, "doubleSided": two_sided}
        if normal is not None:
            material["normalTexture"] = {"index": normal}
        if alpha == "mask":
            material |= {"alphaMode": "MASK", "alphaCutoff": 0.5}
        elif alpha == "blend":
            material["alphaMode"] = "BLEND"
        extensions = dict(more or {})
        if glow:
            material["emissiveFactor"] = list(glow)
            extensions["KHR_materials_emissive_strength"] = {"emissiveStrength": nits}
        if extensions:
            material["extensions"] = extensions
            for extension in extensions:
                if extension not in self.doc["extensionsUsed"]:
                    self.doc["extensionsUsed"].append(extension)
        assert name not in self.material_of, name
        self.doc["materials"].append(material)
        self.material_of[name] = len(self.doc["materials"]) - 1

    def mesh(self, name, parts):
        """`parts`: (geometry, material name) pairs. A geometry used by
        more than one mesh is stored once: every ball is the same ball."""
        primitives = []
        for part, material in parts:
            if id(part) not in self.stored:
                self.stored[id(part)] = (part, {
                    "attributes": {
                        "POSITION": self.accessor(part["p"], "VEC3", target=34962, bounds=True),
                        "NORMAL": self.accessor(part["n"], "VEC3", target=34962),
                        "TANGENT": self.accessor(part["g"], "VEC4", target=34962),
                        "TEXCOORD_0": self.accessor(part["t"], "VEC2", target=34962),
                    },
                    "indices": self.accessor(part["i"], "SCALAR", U32, target=34963),
                })
            kept = self.stored[id(part)][1]
            primitives.append({"attributes": dict(kept["attributes"]), "indices": kept["indices"],
                               "material": self.material_of[material]})
        self.doc["meshes"].append({"name": name, "primitives": primitives})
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

    def write(self, path):
        self.doc["extensionsUsed"].sort()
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


# ------------------------------------------------------------- the layout
#
# Three rows. Against the wall: decals, glass, glow, the paper screen. In
# the middle, on benches: the four rows of balls. At the front: the
# cobbles on the floor and, to the right, the cut-outs and the panes.
# pack.toml places its lights, decals and cameras by these numbers.

WALL = -6.0                 # z of the wall's face
BALL = 0.25                 # a ball's radius
BENCH = (-1.5, 0.6, 0.7)    # the benches: z of their middle, height, depth
ROUGHNESS_X, METAL_X, LACQUER_X, BRUSHED_X = -5.9, -2.1, 1.3, 4.6
DECALS_X = -5.6             # the plaster panel's middle; its face is at z = -5.9
GLASS_X, GLASS_Z = -1.2, -5.0
GLOW_X = 2.7
PAPER_X, PAPER_Z = 6.0, -4.62
COBBLES_X, COBBLES_Z = -2.1, 1.0   # under the metals' light
FENCE_X, PANES_X, CUT_OUTS_Z = 6.2, 7.2, 2.5

SIGNS = [
    "roughness 0.05 0.25 0.5 0.75 1", "gold copper steel aluminium iron", "lacquer, bare, lacquer, bare",
    "brushed 0 0.5 1 and 1 turned", "glass: index 1 1.33 1.5 2.4 and a pane", "glow 1 4 16 64",
    "cobbles: with depth, without", "decals", "cut-outs", "tinted panes", "paper screen",
    "bevy-render-targets: the gallery",
]


def row(middle, count, step=0.7):
    """Where `count` things stand along x, `step` apart, about `middle`."""
    return [middle + step * (k - (count - 1) / 2) for k in range(count)]


def build(cobbles_colour, cobbles_normal):
    g = Gltf()
    chart, grid, fence = (g.texture(make()) for make in (chart_texture, grid_texture, fence_texture))
    labels_png, label_at = labels_texture(SIGNS)
    labels = g.texture(labels_png)
    cobbles, cobbles_n = g.texture(cobbles_colour), g.texture(cobbles_normal)

    # What the room is made of.
    g.material("Floor", texture=grid, rough=0.85)
    g.material("Wall", colour=(0.72, 0.72, 0.70, 1), rough=0.9)
    g.material("Bench", colour=(0.30, 0.30, 0.31, 1), rough=0.7)
    g.material("Steel", colour=(0.05, 0.05, 0.055, 1), rough=0.45, metal=0.8)
    g.material("Black", colour=(0.012, 0.012, 0.012, 1), rough=1.0)
    g.material("Chart", texture=chart, rough=0.6)
    g.material("Labels", texture=labels, rough=0.7)

    still = {name: [] for name in g.material_of}

    def sign(text, x, y, z, high=0.22, lean=0):
        """A sign with its middle there, upright or leaning back by `lean`
        degrees. Returns its width."""
        uv, aspect = label_at[text]
        still["Labels"].append(moved(turned(quad(high * aspect, high, uv), "x", -lean), x, y, z))
        return high * aspect

    ball = sphere(BALL)

    def balls(station, x, z, y, each):
        """A row of balls. `each`: (what the ball is called, its material)."""
        for at, (name, material) in zip(x, each):
            g.node(f"{station} {name}", g.mesh(f"{station} {name}", [(ball, material)]), at=(at, y, z))

    def bench(middle, count, text):
        """A bench for `count` balls, with its sign on the front."""
        z, high, deep = BENCH
        wide = 0.7 * (count - 1) + 0.6
        still["Bench"].append(moved(box(wide, high, deep), middle, high / 2, z))
        assert sign(text, middle, high / 2, z + deep / 2 + 0.01) <= wide, text
        return row(middle, count), z, high + BALL

    # The ground, the wall behind everything, and the name on it.
    still["Floor"].append(moved(box(24, 0.2, 20, tile=1.0), y=-0.1, z=4.0))
    still["Wall"].append(moved(box(24, 4.5, 0.3), y=2.25, z=WALL - 0.15))
    sign("bevy-render-targets: the gallery", 0, 3.7, WALL + 0.02, high=0.45)

    # ---- 1. Roughness: one red that is not a metal, from polished to chalk.
    values = (0.05, 0.25, 0.5, 0.75, 1.0)
    for value in values:
        g.material(f"RedRough{round(value * 100):03}", colour=(0.75, 0.06, 0.05, 1), rough=value)
    x, z, y = bench(ROUGHNESS_X, 5, "roughness 0.05 0.25 0.5 0.75 1")
    balls("Roughness", x, z, y, [(f"{value:g}", f"RedRough{round(value * 100):03}") for value in values])

    # ---- 2. Metal: five metals, each rougher than the last.
    metals = (("Gold", (1.0, 0.766, 0.336)), ("Copper", (0.955, 0.637, 0.538)), ("Steel", (0.62, 0.61, 0.59)),
              ("Aluminium", (0.913, 0.921, 0.925)), ("Iron", (0.43, 0.42, 0.41)))
    for k, (name, colour) in enumerate(metals):
        g.material(f"Metal{name}", colour=(*colour, 1), rough=0.1 + 0.125 * k, metal=1.0)
    x, z, y = bench(METAL_X, 5, "gold copper steel aluminium iron")
    balls("Metal", x, z, y, [(name.lower(), f"Metal{name}") for name, _ in metals])

    # ---- 3. Lacquer: the same rough paint with a clear coat over it, and without.
    coat = {"KHR_materials_clearcoat": {"clearcoatFactor": 1.0, "clearcoatRoughnessFactor": 0.03}}
    paints = (("Blue", (0.03, 0.12, 0.5)), ("Orange", (0.7, 0.2, 0.03)))
    each = []
    for name, colour in paints:
        g.material(f"Lacquer{name}", colour=(*colour, 1), rough=0.6, more=coat)
        g.material(f"Bare{name}", colour=(*colour, 1), rough=0.6)
        each += [(f"{name.lower()} lacquered", f"Lacquer{name}"), (f"{name.lower()} bare", f"Bare{name}")]
    x, z, y = bench(LACQUER_X, 4, "lacquer, bare, lacquer, bare")
    balls("Lacquer", x, z, y, each)

    # ---- 4. Brushed metal: how strongly it is brushed, and the last brushed
    # the other way. The brushing runs round the ball, pole to the top.
    brushings = (("000", 0.0, 0.0), ("050", 0.5, 0.0), ("100", 1.0, 0.0), ("100Turned", 1.0, math.pi / 2))
    for name, strength, rotation in brushings:
        g.material(f"Brushed{name}", colour=(0.75, 0.75, 0.77, 1), rough=0.35, metal=1.0, more={
            "KHR_materials_anisotropy": {"anisotropyStrength": strength, "anisotropyRotation": rotation}})
    x, z, y = bench(BRUSHED_X, 4, "brushed 0 0.5 1 and 1 turned")
    balls("Brushed", x, z, y, [(name, f"Brushed{name}") for name, _, _ in brushings])

    # ---- 5. Glass: four balls by how much they bend light, two of them
    # coloured through their depth, and a flat pane. The chart is a metre
    # behind them, on the wall.
    def glass(name, index, thick, tint=None):
        volume = {"thicknessFactor": thick}
        if tint:
            volume |= {"attenuationDistance": 0.5, "attenuationColor": list(tint)}
        g.material(name, rough=0.02, more={
            "KHR_materials_transmission": {"transmissionFactor": 1.0},
            "KHR_materials_ior": {"ior": index},
            "KHR_materials_volume": volume})
    glass("GlassIor100", 1.0, 2 * BALL)
    glass("GlassIor133", 1.33, 2 * BALL, tint=(0.35, 0.75, 0.95))
    glass("GlassIor150", 1.5, 2 * BALL, tint=(0.4, 0.85, 0.5))
    glass("GlassIor240", 2.4, 2 * BALL)
    glass("GlassPane", 1.5, 0.02)
    x = row(GLASS_X, 5, step=0.75)
    still["Bench"].append(moved(box(4.0, 0.6, 0.5), GLASS_X, 0.3, GLASS_Z))
    sign("glass: index 1 1.33 1.5 2.4 and a pane", GLASS_X, 0.3, GLASS_Z + 0.26)
    balls("Glass", x[:4], GLASS_Z, 0.6 + BALL,
          [(index, f"GlassIor{index.replace('.', ''):0<3}") for index in ("1", "1.33", "1.5", "2.4")])
    g.node("Glass pane", g.mesh("Glass pane", [(box(0.5, 0.8, 0.02), "GlassPane")]), at=(x[4], 1.0, GLASS_Z))
    still["Chart"].append(moved(quad(3.9, 1.3, (0, 0, 3, 1)), GLASS_X, 0.95, WALL + 0.02))

    # Bevy shows what a thing emits as it is, whatever the camera's exposure
    # (a material's emissive_exposure_weight is 0): one is white. So the four
    # bars are a twentieth of white times 1, 4, 16 and 64: a dim bar, a grey
    # one, one that is nearly white and one three times over white, which is
    # the one bloom has to show.
    GLOW_BASE = (0.05, 0.05, 0.05)
    # ---- 6. Glow: four bars, each four times as bright as the last, in a
    # black recess that no lamp is aimed at.
    still["Black"] += [
        moved(box(2.6, 1.7, 0.05), GLOW_X, 0.85, WALL + 0.025),
        moved(box(0.1, 1.6, 1.0), GLOW_X - 1.25, 0.8, WALL + 0.5),
        moved(box(0.1, 1.6, 1.0), GLOW_X + 1.25, 0.8, WALL + 0.5),
        moved(box(2.6, 0.1, 1.0), GLOW_X, 1.65, WALL + 0.5),
        moved(box(2.4, 0.02, 1.0), GLOW_X, 0.011, WALL + 0.5),
    ]
    for at, strength in zip(row(GLOW_X, 4, step=0.55), (1, 4, 16, 64)):
        g.material(f"Glow{strength}", colour=(0, 0, 0, 1), glow=GLOW_BASE, nits=float(strength))
        still[f"Glow{strength}"] = [moved(box(0.06, 1.0, 0.06), at, 0.8, WALL + 0.5)]
    sign("glow 1 4 16 64", GLOW_X, 1.95, WALL + 0.02, high=0.24)

    # ---- 7. Depth in a flat surface: two slabs of the same cobbles, two
    # metres square, each a flat rectangle. The manifest gives the left
    # one, CobblesDeep, the height map.
    g.material("CobblesDeep", texture=cobbles, normal=cobbles_n, rough=0.85)
    g.material("CobblesFlat", texture=cobbles, normal=cobbles_n, rough=0.85)
    for material, x in (("CobblesDeep", COBBLES_X - 1.05), ("CobblesFlat", COBBLES_X + 1.05)):
        still[material] = [moved(lying(2.0, 2.0, (0, 0, 2, 2)), x, 0.05, COBBLES_Z)]
        still["Bench"] += [  # a kerb round it
            moved(box(2.1, 0.07, 0.05), x, 0.035, COBBLES_Z - 1.025), moved(box(2.1, 0.07, 0.05), x, 0.035, COBBLES_Z + 1.025),
            moved(box(0.05, 0.07, 2.0), x - 1.025, 0.035, COBBLES_Z), moved(box(0.05, 0.07, 2.0), x + 1.025, 0.035, COBBLES_Z),
        ]
    # Its sign lies back on the floor, so that it hides nothing of the slabs
    # from a low view.
    sign("cobbles: with depth, without", COBBLES_X, 0.065, COBBLES_Z + 1.45, lean=60)

    # ---- 8. Decals: bare plaster and a patch of concrete in front of it.
    # The marks on them are the manifest's.
    g.material("Plaster", colour=(0.78, 0.76, 0.72, 1), rough=0.95)
    g.material("Concrete", colour=(0.42, 0.42, 0.41, 1), rough=0.9)
    still["Plaster"] = [moved(box(4.0, 2.4, 0.1), DECALS_X, 1.2, WALL + 0.05)]
    still["Concrete"] = [moved(box(4.0, 0.02, 2.0), DECALS_X, 0.01, WALL + 1.1)]
    sign("decals", DECALS_X, 2.62, WALL + 0.02, high=0.28)

    # ---- 9. Cut-outs and blended layers, with a chart a metre behind both.
    g.material("ChainLink", texture=fence, rough=0.5, metal=0.6, alpha="mask", two_sided=True)
    still["ChainLink"] = [moved(quad(1.4, 1.8, (0, 0, 7.0, 9.0)), FENCE_X, 0.95, CUT_OUTS_Z)]
    still["Steel"] += [
        moved(box(0.05, 1.9, 0.05), FENCE_X - 0.725, 0.95, CUT_OUTS_Z),
        moved(box(0.05, 1.9, 0.05), FENCE_X + 0.725, 0.95, CUT_OUTS_Z),
        moved(box(1.5, 0.05, 0.05), FENCE_X, 1.875, CUT_OUTS_Z),
    ]
    sign("cut-outs", FENCE_X, 0.14, CUT_OUTS_Z + 0.12)
    # Four panes one behind the other, 15 cm apart, each a node of its own
    # with its middle at its place, and each a step to the right of the one
    # in front so that every overlap can be seen.
    pane = quad(1.0, 1.4)
    # Tints: what each lets through of red, green and blue. The manifest has
    # them multiply what is behind them, as a filter does; a scene file can
    # only say "blended", under which the pane in front would be most of what
    # is seen: in the first version the front pane was the dominant colour.
    paints = (("Red", (1.0, 0.35, 0.3)), ("Green", (0.4, 1.0, 0.45)), ("Blue", (0.4, 0.55, 1.0)),
              ("Yellow", (1.0, 0.9, 0.3)))
    for k, (name, colour) in enumerate(paints):
        g.material(f"Pane{name}", colour=(*colour, 1.0), rough=0.1, alpha="blend", two_sided=True)
        g.node(f"Pane {k + 1} {name.lower()}", g.mesh(f"Pane {name.lower()}", [(pane, f"Pane{name}")]),
               at=(PANES_X + 0.15 * k, 0.75, CUT_OUTS_Z - 0.15 * k))
    still["Steel"].append(moved(box(1.6, 0.05, 0.6), PANES_X + 0.225, 0.025, CUT_OUTS_Z - 0.225))
    sign("tinted panes", PANES_X + 0.225, 0.14, CUT_OUTS_Z + 0.12)
    behind = (FENCE_X - 0.7 + PANES_X + 0.95) / 2  # the middle of the two
    still["Bench"] += [
        moved(box(2.75, 1.45, 0.05), behind, 0.95, CUT_OUTS_Z - 1.03),
        moved(box(0.06, 0.225, 0.06), behind - 1.0, 0.1125, CUT_OUTS_Z - 1.03),
        moved(box(0.06, 0.225, 0.06), behind + 1.0, 0.1125, CUT_OUTS_Z - 1.03),
    ]
    still["Chart"].append(moved(quad(2.6, 1.3, (0, 0, 2, 1)), behind, 0.95, CUT_OUTS_Z - 1.0))

    # ---- 10. Light through thin things: a paper screen across the front of
    # a closed booth, bars 30 cm behind it, and room behind those for the
    # manifest's lamp. The booth keeps that lamp's light off everything else.
    g.material("PaperScreen", colour=(0.92, 0.90, 0.86, 1), rough=0.9, two_sided=True)
    still["PaperScreen"] = [moved(quad(1.5, 2.0), PAPER_X, 1.0, PAPER_Z)]
    still["Wall"] += [
        moved(box(0.1, 2.3, 1.4), PAPER_X - 0.8, 1.15, WALL + 0.7),
        moved(box(0.1, 2.3, 1.4), PAPER_X + 0.8, 1.15, WALL + 0.7),
        moved(box(1.7, 0.1, 1.4), PAPER_X, 2.35, WALL + 0.7),
        moved(box(1.5, 0.3, 0.1), PAPER_X, 2.15, WALL + 1.35),
    ]
    for x in (PAPER_X - 0.35, PAPER_X + 0.1, PAPER_X + 0.5):
        still["Steel"].append(moved(box(0.06, 2.0, 0.06), x, 1.0, PAPER_Z - 0.3))
    still["Steel"].append(moved(box(1.5, 0.06, 0.06), PAPER_X, 1.35, PAPER_Z - 0.3))
    sign("paper screen", PAPER_X, 2.15, WALL + 1.41, high=0.2)

    # Everything else stands still in one mesh, with a part for each material.
    parts = [(merged(geoms), name) for name, geoms in still.items() if geoms]
    g.node("Gallery", g.mesh("Gallery", parts))
    return g


if __name__ == "__main__":
    folder = sys.argv[1] if len(sys.argv) > 1 else "."
    colour, normal, height = cobbles_textures()
    files = {
        "textures/cobbles_height.png": height,
        "decals/arrow.png": arrow_decal(),
        "decals/number.png": number_decal(),
        "decals/stain.png": stain_decal(),
        "decals/crack.png": crack_decal(),
    }
    for name, data in files.items():
        path = f"{folder}/{name}"
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as out:
            out.write(data)
        print(f"{path}: {len(data)} bytes")
    built = build(colour, normal)
    path = f"{folder}/gallery.glb"
    size = built.write(path)
    doc = built.doc
    triangles = sum(doc["accessors"][p["indices"]]["count"] // 3 for m in doc["meshes"] for p in m["primitives"])
    print(f"{path}: {size} bytes, {len(doc['nodes'])} nodes, {len(doc['meshes'])} meshes, "
          f"{triangles} triangles in them, {len(doc['materials'])} materials")
