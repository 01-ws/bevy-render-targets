# Inside Blender 4.5: Jungle Ruins' unique pieces (terrain, pyramid, banyan,
# river, creek) as glTF, with the authored camera at the origin.
#
#   blender -b --factory-startup --python jungle_scene.py -- <JungleRuins/USD> <out_dir>
#
# Two files, so that neither is too large to pass around: terrain.glb (the
# ground) and ruins.glb (the pyramid, the banyan, the river and the creek).
import bpy, sys, os, json, struct, time
import numpy as np

args = sys.argv[sys.argv.index("--") + 1:]
root, out = args[0], args[1]
CAMERA = (572.5, 766.5, 0.0)

# What is brought in, the share of its triangles that is kept (1: all), and
# the side its textures are scaled to.
PIECES = [
    ("elements/Terrain/Terrain_Cinematic.usd", 1.0, 4096, "terrain"),
    ("elements/Pyramid/Pyramid.usd", 1.0, 1024, "ruins"),
    ("elements/Banyan/Banyan.usd", 0.15, 2048, "ruins"),
    ("elements/River/River.usd", 1.0, 1024, "ruins"),
    ("elements/Creek/Creek.usd", 1.0, 1024, "ruins"),
]

bpy.ops.wm.read_factory_settings(use_empty=True)
started = time.time()
sides = {}
files = {}
for rel, share, side, file in PIECES:
    before_objects = set(bpy.data.objects)
    before_images = set(bpy.data.images)
    bpy.ops.wm.usd_import(filepath=os.path.join(root, rel))
    for img in set(bpy.data.images) - before_images:
        sides[img.name] = side
    for obj in set(bpy.data.objects) - before_objects:
        if obj.type != 'MESH':
            continue
        files.setdefault(file, []).append(obj)
        if share < 1.0:
            mod = obj.modifiers.new("reduce", 'DECIMATE')
            mod.ratio = share
            bpy.context.view_layer.objects.active = obj
            for o in bpy.context.selected_objects:
                o.select_set(False)
            obj.select_set(True)
            bpy.ops.object.modifier_apply(modifier=mod.name)
        obj.data.name = obj.name
        print("PIECE", rel, obj.name, sum(len(p.vertices) - 2 for p in obj.data.polygons), "triangles",
              round(time.time() - started), "s", flush=True)

# The authored camera becomes the origin: every root moves by it.
for obj in bpy.data.objects:
    if obj.parent is None:
        obj.location.x -= CAMERA[0]
        obj.location.y -= CAMERA[1]

for img in bpy.data.images:
    if img.source != 'FILE' or not img.filepath or img.size[0] == 0:
        continue
    side = sides.get(img.name, 2048)
    w, h = img.size
    if max(w, h) > side:
        scale = side / max(w, h)
        img.scale(max(1, round(w * scale)), max(1, round(h * scale)))
    if not img.packed_file:
        img.pack()
    print("IMAGE", img.name, list(img.size), flush=True)

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fix_glb import fix
os.makedirs(out, exist_ok=True)
for file, objects in files.items():
    for o in bpy.data.objects:
        o.select_set(o in objects)
    target = os.path.join(out, file + ".glb")
    bpy.ops.export_scene.gltf(
        filepath=target, export_format='GLB', use_selection=True,
        export_apply=True, export_yup=True, export_materials='EXPORT',
        export_image_format='AUTO', export_animations=False, export_skins=False,
        export_morph=False, export_cameras=False, export_lights=False,
    )
    print("DONE", file + ".glb", round(os.path.getsize(target) / 1e6, 1), "MB,", fix(target),
          round(time.time() - started), "s", flush=True)
