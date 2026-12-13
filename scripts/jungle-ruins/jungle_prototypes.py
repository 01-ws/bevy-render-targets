# Inside Blender 4.2: the plants and trees Jungle Ruins places, as glTF
# prototypes for bevy_render_scatter: each as it is modelled, and after it
# the levels of detail the engine chooses among as it runs.
#
#   blender -b --factory-startup --python jungle_prototypes.py -- <JungleRuins> <library.json> <instancers.npz> <out_dir> [only.blend]
#
# Which meshes: the ones the scene's point instancers name
# (jungle_dump.py's instancers.npz), each found in the library by its name
# (extract_jungle.py's library.json). One .glb for each library file, and a
# prototypes.json that says what is in them.
#
# Nothing here is chosen for a camera or a GPU. The levels are made by one
# rule, the same for every mesh:
#
# - level 0 is the mesh as modelled, with its modifiers applied;
# - a level of more than MOST triangles is not kept. Bevy holds every mesh
#   of a file in GPU memory whether it is drawn or not, and a tree modelled
#   in a third of a million triangles is one only a camera inside its crown
#   would call for: it begins at its level 1;
# - each level after it has a third of the triangles of the one before
#   (edge collapse; where that stops short because a leaf card cannot go
#   below its two triangles, cards are dropped and the rest enlarged);
# - no level drops more than half the cards: past that a plant is its stems
#   with a few leaves on them, and reads as broken from any distance. The
#   chain ends there, and the engine draws fewer copies instead of worse
#   ones. (What a far tree wants is an impostor, which is not made yet.);
# - the chain ends below LEAST triangles, or where a level is no longer a
#   fifth smaller than the one before;
# - textures are scaled to 2048 pixels for a mesh over four metres and to
#   1024 for the rest.
import bpy, sys, os, json, struct, time
import numpy as np

args = sys.argv[sys.argv.index("--") + 1:]
root, library_json, instancers, out = args[0], args[1], args[2], args[3]
only = args[4] if len(args) > 4 else None
library = os.path.join(root, "Blender", "Demo Library", "Foliage")
textures = os.path.join(root, "textures")
os.makedirs(out, exist_ok=True)

STEP = 3.0
LEAST = 24
MOST = 150000
FEWEST_CARDS = 0.5
MOST_LEVELS = 9

where = {}
for file, entry in json.load(open(library_json)).items():
    for obj in entry.get("objects", []):
        where[obj["name"]] = (file, max(obj["dimensions"]))
wanted = {}
for key in np.load(instancers).files:
    name = key.split("/")[1]
    file, size = where[name]
    wanted.setdefault(file, set()).add(name)

by_name = {}
for folder, _, files in os.walk(textures):
    for name in files:
        by_name[name.lower()] = os.path.join(folder, name)

def prepare_images(side):
    for img in bpy.data.images:
        if img.source != 'FILE' or not img.filepath:
            continue
        path = bpy.path.abspath(img.filepath)
        if not os.path.exists(path):
            found = by_name.get(os.path.basename(path).lower())
            if not found:
                print("MISSING", img.filepath, flush=True)
                continue
            img.filepath = found
            img.reload()
        if img.size[0] == 0:
            continue
        w, h = img.size
        if max(w, h) > side:
            scale = side / max(w, h)
            img.scale(max(1, round(w * scale)), max(1, round(h * scale)))
        # Packed, so that the exporter writes what is in memory and not the
        # file it came from.
        if not img.packed_file:
            img.pack()

def prepare_materials():
    for m in bpy.data.materials:
        if not m.use_nodes:
            continue
        for node in m.node_tree.nodes:
            if node.type == 'BSDF_PRINCIPLED':
                alpha = node.inputs.get("Alpha")
                if alpha is not None and alpha.is_linked:
                    # Leaves are cut out, not blended: blended foliage has no
                    # order to be drawn in and casts no shadow.
                    m.blend_method = 'CLIP'
                    m.alpha_threshold = 0.5
                # Subsurface and transmission have no glTF core equivalent
                # that Bevy reads from a file; the leaf's colour stays.

def collapse(copy, ratio):
    mod = copy.modifiers.new("reduce", 'DECIMATE')
    mod.ratio = ratio
    mod.use_collapse_triangulate = True
    bpy.context.view_layer.objects.active = copy
    for o in bpy.context.selected_objects:
        o.select_set(False)
    copy.select_set(True)
    bpy.ops.object.modifier_apply(modifier=mod.name)

def reduced(obj, ratio, name):
    copy = obj.copy()
    copy.data = obj.data.copy()
    bpy.context.scene.collection.objects.link(copy)
    collapse(copy, ratio)
    copy.name = name
    copy.data.name = name
    return copy

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fix_glb import fix

def thinned(obj, keep):
    """Drops all but a share of a mesh's leaf cards and enlarges the rest.

    A tree's leaves are thousands of separate cards, and edge collapse
    cannot take a card below its two triangles: a tree stops at eight
    thousand. Past that the way down is fewer cards, each made larger so
    that the crown still covers what it covered."""
    import numpy as np
    me = obj.data
    n = len(me.vertices)
    polys = len(me.polygons)
    if n == 0 or polys == 0:
        return
    corners = np.empty(len(me.loops), dtype=np.int64)
    me.loops.foreach_get("vertex_index", corners)
    starts = np.empty(polys, dtype=np.int64)
    totals = np.empty(polys, dtype=np.int64)
    me.polygons.foreach_get("loop_start", starts)
    me.polygons.foreach_get("loop_total", totals)
    face_of_corner = np.repeat(np.arange(polys), totals)
    first_vertex = corners[starts]
    # Which island each vertex is in: the least vertex index it is joined to.
    label = np.arange(n)
    while True:
        low = np.full(polys, n, dtype=np.int64)
        np.minimum.at(low, face_of_corner, label[corners])
        new = label.copy()
        np.minimum.at(new, corners, low[face_of_corner])
        new = new[new]
        if np.array_equal(new, label):
            break
        label = new
    island = label[first_vertex]
    faces_in = np.bincount(island, minlength=n)
    # A card is a small island; the trunk and the boughs are large ones.
    card = faces_in[island] <= 24
    mixed = (island * 2654435761) % 1000003
    drop = card & (mixed >= int(keep * 1000003))
    co = np.empty(n * 3, dtype=np.float64)
    me.vertices.foreach_get("co", co)
    co = co.reshape(-1, 3)
    counts = np.bincount(label, minlength=n).astype(np.float64)
    centre = np.stack([np.bincount(label, weights=co[:, i], minlength=n) for i in range(3)], axis=1)
    centre[counts > 0] /= counts[counts > 0][:, None]
    is_card_vertex = np.bincount(label, minlength=n)[label] <= 60
    # Less than the cards lost would call for: a card three times its size
    # is a blade, not a leaf.
    grow = min(1.0 / np.sqrt(keep), 1.7)
    co = np.where(is_card_vertex[:, None], centre[label] + (co - centre[label]) * grow, co)
    me.vertices.foreach_set("co", co.reshape(-1))
    import bmesh
    bm = bmesh.new()
    bm.from_mesh(me)
    bm.faces.ensure_lookup_table()
    gone = [bm.faces[i] for i in np.nonzero(drop)[0]]
    bmesh.ops.delete(bm, geom=gone, context='FACES')
    bm.to_mesh(me)
    bm.free()
    me.update()

def triangles_of(obj):
    return sum(len(p.vertices) - 2 for p in obj.data.polygons)

def glb_meshes(path):
    """What a .glb holds: for each mesh, its triangles and its bounding radius."""
    f = open(path, "rb")
    f.read(12)
    length, _ = struct.unpack("<II", f.read(8))
    doc = json.loads(f.read(length))
    found = {}
    for mesh in doc["meshes"]:
        triangles, low, high = 0, [1e30] * 3, [-1e30] * 3
        for primitive in mesh["primitives"]:
            triangles += doc["accessors"][primitive["indices"]]["count"] // 3
            position = doc["accessors"][primitive["attributes"]["POSITION"]]
            low = [min(a, b) for a, b in zip(low, position["min"])]
            high = [max(a, b) for a, b in zip(high, position["max"])]
        radius = 0.5 * sum((h - l) ** 2 for l, h in zip(low, high)) ** 0.5
        found[mesh["name"]] = {"triangles": triangles, "radius": round(radius, 4), "parts": len(mesh["primitives"])}
    return found

report = {}
for file, names in sorted(wanted.items()):
    if only and file != only:
        continue
    started = time.time()
    bpy.ops.wm.open_mainfile(filepath=os.path.join(library, file), load_ui=False)
    prepare_images(2048 if max(where[name][1] for name in names) > 4.0 else 1024)
    prepare_materials()
    scene = bpy.context.scene
    keep = []
    for obj in [o for o in bpy.data.objects if o.type == 'MESH' and o.name in names]:
        if obj.name not in scene.collection.all_objects:
            try:
                scene.collection.objects.link(obj)
            except RuntimeError:
                pass
        obj.hide_set(False)
        obj.hide_viewport = False
        # The scatter places copies by position, rotation and scale: the
        # prototype itself stands at the origin as it was modelled.
        obj.parent = None
        obj.location = (0, 0, 0)
        obj.rotation_euler = (0, 0, 0)
        obj.scale = (1, 1, 1)
        # As modelled means with what its modifiers make of it.
        bpy.context.view_layer.objects.active = obj
        for o in bpy.context.selected_objects:
            o.select_set(False)
        obj.select_set(True)
        if obj.modifiers:
            bpy.ops.object.convert(target='MESH')
        obj.data.name = obj.name
        full = triangles_of(obj)
        if full <= MOST:
            keep.append(obj)
        made = [full]
        for n in range(1, MOST_LEVELS):
            target = full / STEP ** n
            if target < LEAST:
                break
            low = reduced(obj, target / full, f"{obj.name}.lod{n}")
            got = triangles_of(low)
            last = False
            if got > target * 1.25:
                last = target / got < FEWEST_CARDS
                thinned(low, max(target / got, FEWEST_CARDS))
                got = triangles_of(low)
            if got > made[-1] * 0.8 or got == 0:
                bpy.data.objects.remove(low, do_unlink=True)
                break
            if got <= MOST:
                keep.append(low)
            made.append(got)
            if last:
                break
        print("PROTO", file, obj.name, made, flush=True)
    for o in bpy.data.objects:
        o.select_set(o in keep)
    stem = os.path.splitext(file)[0].replace("STT_", "").replace("_Textured", "")
    target = os.path.join(out, stem + ".glb")
    bpy.ops.export_scene.gltf(
        filepath=target, export_format='GLB', use_selection=True,
        export_apply=True, export_yup=True, export_materials='EXPORT',
        export_image_format='AUTO', export_animations=False, export_skins=False,
        export_morph=False, export_cameras=False, export_lights=False,
    )
    masked = fix(target)
    meshes = glb_meshes(target)
    kinds = {}
    for name in sorted(names):
        levels = [name] if name in meshes else []
        levels += sorted((m for m in meshes if m.startswith(name + ".lod")), key=lambda m: int(m.rsplit(".lod", 1)[1]))
        if not levels:
            print("NOT EXPORTED", file, name, flush=True)
            continue
        kinds[name] = {"radius": meshes[levels[0]]["radius"],
                       "levels": [{"mesh": m, "triangles": meshes[m]["triangles"], "parts": meshes[m]["parts"]} for m in levels]}
    report[stem] = kinds
    print("FILE", file, "->", os.path.basename(target), masked, round(os.path.getsize(target) / 1e6, 1), "MB",
          round(time.time() - started), "s", flush=True)
name = "prototypes.json" if not only else "prototypes-" + only + ".json"
json.dump(report, open(os.path.join(out, name), "w"), indent=1)
print("DONE", flush=True)
