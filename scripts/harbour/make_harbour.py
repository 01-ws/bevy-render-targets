"""Makes the Harbour: a beach, a pier, a jetty, things that float, and a
basin for water to fill.

    python scripts/harbour/make_harbour.py assets/packs/harbour/harbour.glb

The scene has no water in it. The pack's manifest
(assets/packs/harbour/pack.toml) lays a sheet of water over it at y = 0 and
names the nodes that float; the engine makes the water and moves them
(docs/water.md, docs/harbour.md).

Its sand, stone, wood, rock and rust are materials from ambientCG
(https://ambientcg.com, CC0 1.0): MATERIALS below names them. Each is
downloaded once, held against its size and SHA-256, and kept in the folder
given as the second argument (target/ambientcg unless said). Their maps go
into the scene file at a smaller size. The banded posts and the gauges are
measures, and are drawn here.

Metres, Y up. The land is towards +Z, the sea towards -Z.
"""
import hashlib
import io
import math
import os
import sys
import urllib.request
import zipfile

import numpy as np
from PIL import Image, ImageDraw

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "range"))
from make_range import (  # noqa: E402
    TIMES, Gltf, about, box, font, geometry, merged, moved, png, quad, sphere, turned,
)

# The ambientCG materials the scene is made of: the asset's id, the size in
# bytes and the SHA-256 of its 1K-JPG archive, and how many metres one
# repeat of it covers here.
MATERIALS = {
    "sand": ("Ground054", 8674949,
              "b325ec2f167dce95a0fabc61a2104641288cf20915419578c3efdb46200c563e", 3.5),
    "stone": ("Bricks076C", 9041171,
              "1e6e40cbadaf97d0be6cc0b1dd973feadf6f005192cb9f2e36470e1ef1458f0f", 2.0),
    "planks": ("Planks023A", 6793089,
              "0d3e5649dcfd41239c9d34c3214c410faec32175d7d77e7de53fba450e33f669", 1.5),
    "rock": ("Rock058", 8109936,
              "4d47ea9579507e4a410d87a78037d0b9c1fb5ecb6cbeba073f5ea0e13b95aa22", 2.0),
    "rust": ("Rust009", 7743455,
              "15b3189498576f145c6aed9b0e153e192ff8147f822be26a1f009f2afcdd6938", 1.0),
}
# The sides of the maps as they go into the scene file: colour, and the rest.
COLOUR_SIDE, DETAIL_SIDE = 1024, 512

# Where the gauge's marks start and end, in metres about the water's level.
GAUGE_LOW, GAUGE_HIGH = -1.25, 1.75
# The basin: the height of its lower floor and of the top of its walls.
BASIN_FLOOR, BASIN_TOP = 2.5, 4.9
# The launch's course: a circle about this place (X, Z), once round in the
# 12 seconds the animation lasts, which is 5.8 m/s.
LAUNCH_ROUND, LAUNCH_RADIUS = (-3.0, -32.0), 11.0


# ---------------------------------------------------------------- geometry

def surface(points, tile=1.0):
    """A sheet through a grid of points (rows, columns, 3). Rows run along
    +Z and columns along +X for a sheet that faces up. Its texture repeats
    every `tile` metres over X and Z."""
    points = np.asarray(points, np.float32)
    rows, cols, _ = points.shape
    normals = np.cross(np.gradient(points, axis=0), np.gradient(points, axis=1))
    normals /= np.maximum(np.linalg.norm(normals, axis=2, keepdims=True), 1e-6)
    indices = []
    for r in range(rows - 1):
        for c in range(cols - 1):
            a = r * cols + c
            b, d, e = a + 1, a + cols, a + cols + 1
            indices += [a, d, e, a, e, b]
    return geometry(points, normals, points[..., [0, 2]] / tile, indices)


def cylinder(radius, height, sides=20, tile=None):
    """A cylinder about the origin, its axis along Y. Its texture goes once
    round and once up, or repeats every `tile` metres."""
    positions, normals, uvs, indices = [], [], [], []
    around = 2 * math.pi * radius / tile if tile else 1.0
    up = height / tile if tile else 1.0
    for k in range(sides + 1):
        a = 2 * math.pi * k / sides
        n = (math.cos(a), 0.0, math.sin(a))
        for y, v in ((-height / 2, up), (height / 2, 0.0)):
            positions.append((radius * n[0], y, radius * n[2]))
            normals.append(n)
            uvs.append((around * k / sides, v))
    for k in range(sides):
        a, b, c, d = 2 * k, 2 * k + 1, 2 * k + 2, 2 * k + 3
        indices += [a, b, d, a, d, c]
    for y, normal in ((height / 2, (0, 1, 0)), (-height / 2, (0, -1, 0))):
        centre = len(positions)
        positions.append((0, y, 0))
        normals.append(normal)
        uvs.append((0.5, 0.5))
        for k in range(sides + 1):
            a = 2 * math.pi * k / sides
            positions.append((radius * math.cos(a), y, radius * math.sin(a)))
            normals.append(normal)
            uvs.append((0.5 + math.cos(a) / 2, 0.5 + math.sin(a) / 2))
        for k in range(sides):
            ring = centre + 1 + k
            indices += [centre, ring + 1, ring] if y > 0 else [centre, ring, ring + 1]
    return geometry(positions, normals, uvs, indices)


def scaled(part, x=1.0, y=1.0, z=1.0):
    """`part` stretched along the axes. Its normals are turned to suit."""
    by = np.array([x, y, z], np.float32)
    normals = part["n"] / by
    normals /= np.maximum(np.linalg.norm(normals, axis=1, keepdims=True), 1e-6)
    return geometry(part["p"] * by, normals, part["t"], part["i"])


def boulder(radius, seed):
    """A sphere pushed in and out, wider than it is high."""
    ball = sphere(1.0, sides=20, rings=12)
    n = ball["p"]
    lumps = (1.0
             + 0.16 * np.sin(3.1 * n[:, 0] + seed) * np.cos(2.3 * n[:, 2] + 2.0 * seed)
             + 0.10 * np.sin(4.7 * n[:, 1] + 3.0 * seed)
             + 0.07 * np.cos(6.3 * n[:, 0] * n[:, 2] + seed))
    ball = geometry(n * lumps[:, None] * radius, ball["n"], ball["t"] * (4.0, 2.0), ball["i"])
    return scaled(ball, 1.0, 0.62, 0.82)


def hull(length, beam, top, keel, stations=16, ribs=10):
    """An open boat's hull about the origin, its bow towards -Z: `top` is
    how high its rim is over the origin and `keel` how far under. The origin
    is on its waterline."""
    points = []
    for i in range(stations + 1):
        u = i / stations
        # A pointed bow, and a stern a little narrower than the middle.
        wide = (u / 0.45) ** 0.6 if u < 0.45 else 1.0 - 0.18 * ((u - 0.45) / 0.55) ** 2
        half = beam / 2 * wide
        # The keel comes up at the bow, and the rim with it.
        lift = (1.0 - min(1.0, u / 0.35)) ** 2
        low = -keel + (keel + top * 0.6) * lift * 0.8
        high = top + 0.18 * lift
        row = []
        for j in range(ribs + 1):
            v = -1.0 + 2.0 * j / ribs
            row.append((half * v, high - (high - low) * (1.0 - abs(v) ** 2.4), (u - 0.5) * length))
        points.append(row)
    shell = surface(points)
    points = np.asarray(points, np.float32)
    # The stern is closed with a board.
    last = points[-1]
    board_p = [tuple(p) for p in last] + [(0.0, float(last[0][1]), float(last[0][2]))]
    centre = len(board_p) - 1
    board_i = []
    for j in range(len(last) - 1):
        board_i += [centre, j, j + 1]
    board = geometry(board_p, [(0, 0, 1)] * len(board_p), [(0.5, 0.5)] * len(board_p), board_i)
    return merged([shell, board])


def swapped(part):
    """`part` with its texture turned a quarter: what ran along it runs
    across it."""
    return geometry(part["p"], part["n"], part["t"][:, ::-1], part["i"])


# ---------------------------------------------------------------- textures

def ambientcg(asset, size, sha256, cache):
    """The colour, normal and roughness maps of an ambientCG material (and
    its metalness map, where it has one), from its 1K-JPG archive: the copy
    in `cache`, or a download."""
    name = f"{asset}_1K-JPG"
    path = os.path.join(cache, name + ".zip")
    if not os.path.isfile(path):
        os.makedirs(cache, exist_ok=True)
        request = urllib.request.Request(f"https://ambientcg.com/get?file={name}.zip",
                                         headers={"User-Agent": "make_harbour/1.0"})
        with urllib.request.urlopen(request) as answer, open(path + ".part", "wb") as out:
            out.write(answer.read())
        os.replace(path + ".part", path)
    data = open(path, "rb").read()
    found = hashlib.sha256(data).hexdigest()
    if len(data) != size or found != sha256:
        raise SystemExit(f"{path}: {len(data)} bytes, SHA-256 {found}; expected {size} bytes, {sha256}")
    maps = {}
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        names = set(archive.namelist())
        for kind in ("Color", "NormalGL", "Roughness", "Metalness"):
            if f"{name}_{kind}.jpg" in names:
                maps[kind] = Image.open(io.BytesIO(archive.read(f"{name}_{kind}.jpg"))).convert("RGB")
    return maps


def jpeg(image, side):
    out = io.BytesIO()
    image.resize((side, side), Image.LANCZOS).save(out, "JPEG", quality=88)
    return out.getvalue()


def picture(g, key, image, side):
    """A map as a JPEG texture of the file, once however many materials
    have it: `key` names it."""
    made = g.__dict__.setdefault("pictures", {})
    if key not in made:
        g.doc["images"].append({"bufferView": g.view(jpeg(image, side)), "mimeType": "image/jpeg"})
        g.doc["textures"].append({"sampler": 0, "source": len(g.doc["images"]) - 1})
        made[key] = len(g.doc["textures"]) - 1
    return made[key]


def surfaced(g, name, of, maps, tint=(1, 1, 1, 1), metal=0.0, two_sided=False):
    """A material of the file with the maps of the ambientCG material `of`:
    its colour, its normals, and its roughness (with its metalness, where
    it has one) as glTF packs them, in green and blue."""
    g.material(name, colour=tint, texture=picture(g, (of, "colour"), maps["Color"], COLOUR_SIDE),
               rough=1.0, metal=metal, two_sided=two_sided)
    material = g.doc["materials"][g.material_of[name]]
    material["normalTexture"] = {"index": picture(g, (of, "normal"), maps["NormalGL"], DETAIL_SIDE)}
    rough = maps["Roughness"].getchannel("G")
    metalness = maps["Metalness"].getchannel("G") if "Metalness" in maps else Image.new("L", rough.size, 255)
    packed = Image.merge("RGB", (Image.new("L", rough.size, 0), rough, metalness))
    material["pbrMetallicRoughness"]["metallicRoughnessTexture"] = {
        "index": picture(g, (of, "rough"), packed, DETAIL_SIDE)}


def bands_texture():
    """Red over white: on a post it is laid so that each band is 25 cm."""
    image = Image.new("RGB", (16, 64), (235, 235, 230))
    ImageDraw.Draw(image).rectangle((0, 0, 16, 31), fill=(190, 30, 25))
    return png(image)


def gauge_texture():
    """A board to read the water's height from: a mark every 10 cm, a
    number every 50 cm, and a red line at the level the water rests at."""
    wide, high = 160, 960
    per_metre = high / (GAUGE_HIGH - GAUGE_LOW)
    image = Image.new("RGB", (wide, high), (240, 240, 235))
    draw = ImageDraw.Draw(image)
    for tenths in range(math.ceil(GAUGE_LOW * 10), math.floor(GAUGE_HIGH * 10) + 1):
        height = tenths / 10
        y = high - (height - GAUGE_LOW) * per_metre
        long = tenths % 5 == 0
        draw.rectangle((0, y - 2, 70 if long else 40, y + 2), fill=(20, 20, 20))
        if long and 20 < y < high - 20:
            draw.text((78, y), f"{height:+.1f}", font=font(30), fill=(20, 20, 20), anchor="lm")
    zero = high - (0.0 - GAUGE_LOW) * per_metre
    draw.rectangle((0, zero - 4, wide, zero + 4), fill=(200, 30, 25))
    return png(image)


# ------------------------------------------------------------------ scene

def ground(x, z):
    """How high the sand is: level land, a beach that goes under the water
    at about z = 18, and a flat bottom 8 m down from z = -46 outwards. A
    ridge of dunes closes the view behind the land."""
    beach = np.clip(2.0 - (34.0 - z) * 0.125, -8.0, 2.0)
    # The shore is not a ruled line: the sand rolls a little.
    roll = 0.28 * np.sin(x * 0.11) * np.sin(z * 0.07 + 1.0) + 0.1 * np.sin(x * 0.31 + z * 0.23)
    back = np.clip((z - 50.0) / 35.0, 0.0, 1.0)
    dunes = back * back * (3.0 - 2.0 * back) * (7.0 + 1.5 * np.sin(x * 0.06))
    return beach + roll + dunes


def build(cache):
    g = Gltf()
    g.doc["asset"]["generator"] = "bevy-render-targets scripts/harbour/make_harbour.py"
    g.doc["asset"]["copyright"] = (
        "Materials from ambientCG (https://ambientcg.com), CC0 1.0: "
        + ", ".join(asset for asset, *_ in MATERIALS.values()))
    g.doc["scenes"][0]["name"] = "Harbour"
    bands, gauge = (g.texture(make()) for make in (bands_texture, gauge_texture))
    maps = {name: ambientcg(asset, size, sha256, cache) for name, (asset, size, sha256, _) in MATERIALS.items()}
    tile = {name: metres for name, (*_, metres) in MATERIALS.items()}

    for name in ("sand", "stone", "rock", "planks"):
        surfaced(g, name, name, maps[name])
    # Timber that stands in the water is darker than timber that dries.
    surfaced(g, "pile", "planks", maps["planks"], tint=(0.55, 0.5, 0.46, 1))
    surfaced(g, "iron", "rust", maps["rust"], tint=(0.5, 0.45, 0.42, 1), metal=0.6)
    g.material("bands", texture=bands, rough=0.6)
    g.material("gauge", texture=gauge, rough=0.6)
    g.material("red", colour=(0.78, 0.07, 0.05, 1), rough=0.45)
    g.material("yellow", colour=(0.88, 0.66, 0.05, 1), rough=0.45)
    g.material("white", colour=(0.9, 0.9, 0.88, 1), rough=0.55)
    g.material("blue", colour=(0.06, 0.2, 0.55, 1), rough=0.5)
    g.material("boat", colour=(0.85, 0.85, 0.80, 1), rough=0.5, two_sided=True)
    g.material("lamp", colour=(0, 0, 0, 1), glow=(1.0, 0.75, 0.35), nits=4000.0)

    still = {name: [] for name in g.material_of}

    # ---- The sand: fine where the scene is, coarse far out.
    xs = np.concatenate([np.arange(-200, -80, 20), np.arange(-80, 80, 2), np.arange(80, 201, 20)])
    zs = np.concatenate([np.arange(-340, -80, 20), np.arange(-80, 90.1, 2)])
    grid_x, grid_z = np.meshgrid(xs.astype(np.float32), zs.astype(np.float32))
    still["sand"].append(surface(np.stack([grid_x, ground(grid_x, grid_z), grid_z], axis=2), tile=tile["sand"]))

    # ---- The pier: stone, 6 m wide about x = 15, from the land to z = -40,
    # its top 1.8 m over the water.
    still["stone"].append(moved(box(6.0, 12.0, 76.0, tile=2.0), 15.0, -4.2, -2.0))
    for z in range(-36, 33, 8):
        for x in (12.5, 17.5):
            still["iron"].append(moved(cylinder(0.16, 0.5, 14), x, 2.05, z))
            still["iron"].append(moved(cylinder(0.22, 0.08, 14), x, 2.34, z))
    # A beacon at its end.
    still["bands"].append(moved(cylinder(0.32, 3.0, 20, tile=0.5), 15.0, 3.3, -37.5))
    still["iron"].append(moved(cylinder(0.42, 0.12, 20), 15.0, 4.86, -37.5))
    still["lamp"].append(moved(sphere(0.26, 16, 8), 15.0, 5.15, -37.5))

    # The gauge, on the pier's side that faces the jetty.
    board = quad(0.5, GAUGE_HIGH - GAUGE_LOW)
    still["gauge"].append(moved(turned(board, "y", -90), 11.98, (GAUGE_HIGH + GAUGE_LOW) / 2, -6.0))

    # ---- The jetty: planks on piles, 3 m wide about x = -14.5, from the
    # beach to z = -20, its deck 1.2 m over the water.
    # The boards lie across it.
    still["planks"].append(moved(turned(swapped(box(52.0, 0.12, 3.0, tile=tile["planks"])), "y", 90), -14.5, 1.2, 6.0))
    for z in range(-19, 32, 5):
        for x in (-15.8, -13.2):
            still["pile"].append(moved(cylinder(0.16, 11.0, 12, tile=1.0), x, -4.0, z))
        still["pile"].append(moved(box(3.0, 0.16, 0.16), -14.5, 1.06, z))
    # A ladder at its end.
    for x in (-14.8, -14.2):
        still["iron"].append(moved(box(0.05, 2.6, 0.05), x, 0.1, -20.1))
    for k in range(8):
        still["iron"].append(moved(box(0.6, 0.04, 0.04), -14.5, -1.0 + 0.3 * k, -20.1))

    # ---- Posts in open water, banded every 25 cm, to see the swell pass.
    for z in (6.0, -4.0, -14.0):
        still["bands"].append(moved(cylinder(0.1, 12.0, 12, tile=0.5), -3.0, -4.0, z))

    # ---- Rocks where the water meets the sand.
    for x, z, radius, seed in (
        (-34.0, 16.0, 1.9, 1.0), (-37.5, 12.5, 1.3, 2.0), (-30.5, 11.0, 1.0, 3.0),
        (-33.0, 6.0, 1.5, 4.0), (4.5, 15.5, 1.1, 5.0), (7.0, 12.0, 0.8, 6.0),
        (28.0, 14.0, 2.2, 7.0), (32.5, 9.0, 1.4, 8.0), (25.5, 7.5, 1.0, 9.0),
    ):
        still["rock"].append(moved(boulder(radius, seed), x, float(ground(x, z)) + radius * 0.2, z))

    # ---- The basin, on the land: stone, 18 m by 14 m, its walls 2.4 m
    # high. Water is let in at the upper end (the manifest's first spring),
    # fills the upper pool, goes over the weir through its notch and fills
    # the lower pool; a drain at the far corner lets it out again.
    def block(x0, x1, z0, z1, y0, y1):
        return moved(box(x1 - x0, y1 - y0, z1 - z0, tile=2.0), (x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2)

    still["stone"] += [
        block(-46.0, -28.0, 35.0, 49.0, 1.2, BASIN_FLOOR),          # the slab
        block(-46.0, -45.4, 35.0, 49.0, BASIN_FLOOR, BASIN_TOP),    # west wall
        block(-28.6, -28.0, 35.0, 49.0, BASIN_FLOOR, BASIN_TOP),    # east wall
        block(-45.4, -28.6, 35.0, 35.6, BASIN_FLOOR, BASIN_TOP),    # the wall towards the sea
        block(-45.4, -28.6, 48.4, 49.0, BASIN_FLOOR, BASIN_TOP),    # the wall towards the land
        block(-45.4, -40.4, 35.6, 48.4, BASIN_FLOOR, 3.7),          # the upper pool's floor
        block(-40.4, -39.9, 35.6, 41.0, BASIN_FLOOR, 4.3),          # the weir,
        block(-40.4, -39.9, 43.0, 48.4, BASIN_FLOOR, 4.3),
        block(-40.4, -39.9, 41.0, 43.0, BASIN_FLOOR, 4.0),          # and its notch
        block(-35.0, -33.0, 38.0, 40.0, BASIN_FLOOR, 2.9),          # a low block in the lower pool
    ]
    # The pipe the water comes from, and the drain's grate.
    still["iron"].append(moved(turned(cylinder(0.3, 1.2, 16), "z", 90), -45.1, 4.45, 37.0))
    still["iron"].append(moved(cylinder(0.9, 0.03, 24), -30.0, BASIN_FLOOR + 0.015, 47.0))
    # A second gauge, on the lower pool's wall towards the sea: its marks
    # are metres over the pool's floor.
    still["gauge"].append(moved(turned(quad(0.5, GAUGE_HIGH - GAUGE_LOW), "y", 0), -31.0,
                                BASIN_FLOOR - GAUGE_LOW, 35.62))

    scene = g.mesh("Harbour", [(merged(parts), name) for name, parts in still.items() if parts])
    g.node("Harbour", scene)

    # ---- What floats. Each is a node of its own, its origin on its
    # waterline, at y = 0: the manifest's [[float]] entries name them by the
    # first word.
    buoy = g.mesh("Buoy", [
        (moved(scaled(sphere(0.45, 20, 10), 1.0, 0.75, 1.0), y=0.08), "red"),
        (moved(cylinder(0.035, 1.3, 10), y=0.95), "iron"),
        (moved(sphere(0.11, 12, 6), y=1.65), "yellow"),
    ])
    for index, (x, z) in enumerate(((-6.0, -26.0), (3.0, -32.0), (-22.0, -34.0), (2.0, -10.0)), 1):
        g.node(f"Buoy {index}", buoy, at=(x, 0.0, z))

    crate = g.mesh("Crate", [
        (box(0.9, 0.9, 0.9, tile=0.9), "planks"),
        (merged([moved(box(0.94, 0.08, 0.94), y=y) for y in (-0.4, 0.4)]), "pile"),
    ])
    for index, (x, z, turn) in enumerate((
        (-8.0, 4.0, 10.0), (-6.4, 2.6, 40.0), (-9.6, 0.5, 75.0), (3.0, -2.0, 20.0), (5.5, 2.0, 60.0),
    ), 1):
        half = math.radians(turn) / 2
        g.node(f"Crate {index}", crate, at=(x, 0.0, z), rotation=[0.0, math.sin(half), 0.0, math.cos(half)])

    barrel = g.mesh("Barrel", [
        (turned(cylinder(0.3, 0.9, 18, tile=0.9), "x", 90), "blue"),
        (merged([moved(turned(cylinder(0.31, 0.05, 18), "x", 90), z=z) for z in (-0.3, 0.3)]), "iron"),
    ])
    for index, (x, z, turn) in enumerate(((-1.0, 8.0, 30.0), (0.6, 9.4, 110.0), (8.5, -15.0, 70.0)), 1):
        half = math.radians(turn) / 2
        g.node(f"Barrel {index}", barrel, at=(x, 0.0, z), rotation=[0.0, math.sin(half), 0.0, math.cos(half)])

    # A raft: planks on four barrels, 3 m by 4 m.
    raft = g.mesh("Raft", [
        (moved(box(3.0, 0.1, 4.0, tile=1.0), y=0.32), "planks"),
        (merged([moved(turned(cylinder(0.3, 3.4, 16), "x", 90), x=x, y=0.0) for x in (-1.1, 1.1)]), "blue"),
        (moved(cylinder(0.05, 2.2, 10), y=1.45), "pile"),
        (moved(quad(0.7, 0.45), 0.36, 2.3, 0.0), "red"),
    ])
    g.node("Raft", raft, at=(-24.0, 0.0, -8.0))

    # A rowing boat, 4.2 m long, moored off the jetty's end.
    boat = g.mesh("Boat", [
        (hull(4.2, 1.5, 0.38, 0.22), "boat"),
        (merged([moved(box(1.2, 0.05, 0.24), y=0.2, z=z) for z in (-0.5, 0.8)]), "planks"),
        (moved(box(1.5, 0.05, 0.05), y=0.37, z=2.08), "pile"),
    ])
    g.node("Boat", boat, at=(-9.5, 0.0, -17.0), rotation=[0.0, math.sin(0.35), 0.0, math.cos(0.35)])

    # In the basin's lower pool, on its floor until the water lifts them: two
    # crates and a barrel. Their middles are 0.45 m and 0.3 m over the floor.
    for index, (x, z, turn) in enumerate(((-36.5, 44.5, 15.0), (-32.0, 42.5, 50.0)), 1):
        half = math.radians(turn) / 2
        g.node(f"Basin crate {index}", crate, at=(x, BASIN_FLOOR + 0.45, z),
               rotation=[0.0, math.sin(half), 0.0, math.cos(half)])
    g.node("Basin barrel", barrel, at=(-37.5, BASIN_FLOOR + 0.3, 39.5))

    # A launch under way: round the two buoys off the jetty's end, once in
    # every turn of the scene's clock. Its course is the animation's (a
    # node that goes round and faces the way it goes); the launch itself
    # hangs under it, and the water has its height and its lean.
    launch = g.mesh("Launch", [
        (hull(5.6, 1.9, 0.55, 0.3), "boat"),
        (moved(box(1.3, 0.7, 1.6), y=0.55, z=0.4), "blue"),
        (moved(box(1.4, 0.06, 1.8), y=0.93, z=0.4), "white"),
        (moved(box(0.5, 0.5, 0.4), y=0.45, z=2.5), "iron"),
    ])
    course = g.node("Course")
    g.node("Launch", launch, parent=course)
    around = 2.0 * math.pi * TIMES / TIMES[-1]
    places = np.stack([
        LAUNCH_ROUND[0] + LAUNCH_RADIUS * np.cos(around),
        np.zeros_like(around),
        LAUNCH_ROUND[1] + LAUNCH_RADIUS * np.sin(around),
    ], axis=1)
    # The hull's bow is towards -Z: turned to face along the circle.
    g.animate([(course, "translation", places), (course, "rotation", about("y", math.pi - around))])

    # A pontoon: long enough to lie across several waves, and heavy.
    pontoon = g.mesh("Pontoon", [
        (moved(box(3.0, 0.9, 10.0), y=0.05), "yellow"),
        (moved(box(3.0, 0.06, 10.0, tile=1.0), y=0.53), "planks"),
        (merged([moved(cylinder(0.05, 0.9, 10), x, 1.0, z) for x in (-1.4, 1.4) for z in (-4.8, 0.0, 4.8)]), "iron"),
        (merged([moved(box(0.04, 0.04, 9.6), x, 1.45, 0.0) for x in (-1.4, 1.4)]), "iron"),
    ])
    g.node("Pontoon", pontoon, at=(27.0, 0.0, -16.0))
    return g


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "harbour.glb"
    here = os.path.dirname(os.path.abspath(__file__))
    cache = sys.argv[2] if len(sys.argv) > 2 else os.path.join(here, "..", "..", "target", "ambientcg")
    size = build(cache).write(out)
    print(f"{out}: {size / 1024:.0f} KiB")
