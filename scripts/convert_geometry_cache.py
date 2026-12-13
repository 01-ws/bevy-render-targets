# Run inside Blender: an Alembic cache of a mesh that changes every frame
# (a fluid simulation's surface) to a compact, streamed geometry cache for
# bevy_render_geometry_cache.
#
#   blender -b --factory-startup --python convert_geometry_cache.py -- \
#       <in.abc> <out.geocache> <cell_metres> <step_frames> [unit_metres]
#
# cell_metres: vertices are merged on a grid of this size (0 keeps them all).
# step_frames: 1 for the scene's frames, 0.5 for every half frame, ...
# unit_metres: what one unit of the file is, in metres (Intel's are cm: 0.01).
#
# The file (little-endian):
#   8   "BRTGEOC1"
#   u32 frames, f32 frames a second
#   f32 min[3], max[3]       all frames' bounds, metres, Y up
#   f32 speed                the metres a second that a speed byte of 255 is
#   frames x { u64 offset, u32 length, u32 vertices, u32 triangles,
#              f32 min[3], max[3] }
#   blocks, each zlib of:
#     u16 x 3 x vertices     positions, 0..65535 across the frame's bounds
#     u8 x vertices          speed
#     u32 x 3 x triangles    indices, each the zigzag of its difference from
#                            the one before it
import bpy, sys, struct, zlib, time, json
import numpy as np

args = sys.argv[sys.argv.index("--") + 1:]
src, out = args[0], args[1]
cell = float(args[2])
step = float(args[3])
unit = float(args[4]) if len(args) > 4 else 0.01
# The share of triangles to keep by edge collapse (Blender's Decimate),
# before any merging. Merging on a grid is quick and breaks thin sheets of
# water into shards; edge collapse keeps them and takes ten seconds a frame.
collapse = float(args[5]) if len(args) > 5 else 1.0
SPEED = 12.0

bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.wm.alembic_import(filepath=src, as_background_job=False, set_frame_range=True,
                          always_add_cache_reader=True)
scene = bpy.context.scene
fps = scene.render.fps / scene.render.fps_base
objects = [o for o in scene.objects if o.type == 'MESH']
deps = bpy.context.evaluated_depsgraph_get()

def frame_mesh(frame):
    whole = int(np.floor(frame))
    scene.frame_set(whole, subframe=float(frame - whole))
    deps.update()
    positions, speeds, triangles = [], [], []
    base = 0
    for o in objects:
        ev = o.evaluated_get(deps)
        reduced = None
        if collapse < 1.0:
            # A copy of the frame's mesh, reduced by edge collapse.
            reduced = bpy.data.objects.new("reduced", bpy.data.meshes.new_from_object(ev))
            scene.collection.objects.link(reduced)
            if len(reduced.data.polygons) > 64:
                mod = reduced.modifiers.new("collapse", 'DECIMATE')
                mod.ratio = collapse
                mod.use_collapse_triangulate = True
                bpy.context.view_layer.objects.active = reduced
                for other in bpy.context.selected_objects:
                    other.select_set(False)
                reduced.select_set(True)
                bpy.ops.object.modifier_apply(modifier=mod.name)
            me = reduced.data
        else:
            me = ev.to_mesh()
        n = len(me.vertices)
        if n == 0:
            if reduced is None:
                ev.to_mesh_clear()
            else:
                bpy.data.meshes.remove(reduced.data)
            continue
        co = np.empty(n * 3, dtype=np.float32)
        me.vertices.foreach_get("co", co)
        co = co.reshape(-1, 3).astype(np.float64)
        mw = np.array(ev.matrix_world, dtype=np.float64)
        co = co @ mw[:3, :3].T + mw[:3, 3]
        vel = np.zeros((n, 3), dtype=np.float32)
        attribute = me.attributes.get("velocity")
        if attribute is not None and len(attribute.data) == n:
            flat = np.empty(n * 3, dtype=np.float32)
            attribute.data.foreach_get("vector", flat)
            vel = flat.reshape(-1, 3)
        me.calc_loop_triangles()
        t = len(me.loop_triangles)
        tri = np.empty(t * 3, dtype=np.int32)
        me.loop_triangles.foreach_get("vertices", tri)
        positions.append(co)
        speeds.append(np.linalg.norm(vel, axis=1) * unit)
        triangles.append(tri.reshape(-1, 3).astype(np.int64) + base)
        base += n
        if reduced is None:
            ev.to_mesh_clear()
        else:
            bpy.data.meshes.remove(reduced.data)
    if not positions:
        return np.zeros((0, 3)), np.zeros(0), np.zeros((0, 3), dtype=np.int64)
    p = np.concatenate(positions) * unit
    # Blender is Z up; Bevy and glTF are Y up.
    p = np.stack([p[:, 0], p[:, 2], -p[:, 1]], axis=1)
    return p, np.concatenate(speeds), np.concatenate(triangles)

def merge(p, speed, tri):
    """Vertices that share a cell of the grid become one, at their middle."""
    if cell <= 0 or len(p) == 0:
        return p, speed, tri
    grid = np.floor(p / cell).astype(np.int64)
    grid -= grid.min(axis=0)
    key = (grid[:, 0] << 42) | (grid[:, 1] << 21) | grid[:, 2]
    _, inverse, counts = np.unique(key, return_inverse=True, return_counts=True)
    merged = np.stack([np.bincount(inverse, weights=p[:, i]) / counts for i in range(3)], axis=1)
    merged_speed = np.bincount(inverse, weights=speed) / counts
    tri = inverse[tri]
    keep = (tri[:, 0] != tri[:, 1]) & (tri[:, 1] != tri[:, 2]) & (tri[:, 0] != tri[:, 2])
    return merged, merged_speed, tri[keep]

def block(p, speed, tri):
    lo, hi = (p.min(axis=0), p.max(axis=0)) if len(p) else (np.zeros(3), np.zeros(3))
    span = np.maximum(hi - lo, 1e-6)
    q = np.round((p - lo) / span * 65535.0).astype('<u2')
    s = np.round(np.clip(speed / SPEED, 0.0, 1.0) * 255.0).astype(np.uint8)
    # Each triangle turned so that its least index comes first (its winding
    # kept), and the triangles in the order of that index: the differences
    # between one index and the next are then small, and compress.
    tri = tri.astype(np.int64)
    if len(tri):
        turn = np.argmin(tri, axis=1)
        rows = np.arange(len(tri))
        tri = np.stack([tri[rows, turn], tri[rows, (turn + 1) % 3], tri[rows, (turn + 2) % 3]], axis=1)
        tri = tri[np.lexsort((tri[:, 2], tri[:, 1], tri[:, 0]))]
    flat = tri.reshape(-1)
    delta = np.diff(flat, prepend=0)
    zigzag = ((delta << 1) ^ (delta >> 63)).astype('<u4')
    raw = q.tobytes() + s.tobytes() + zigzag.tobytes()
    return zlib.compress(raw, 6), lo, hi

frames = np.arange(scene.frame_start, scene.frame_end + 1e-6, step)
table, blocks = [], []
all_lo, all_hi = np.full(3, np.inf), np.full(3, -np.inf)
started = time.time()
for index, frame in enumerate(frames):
    p, speed, tri = frame_mesh(frame)
    source = (len(p), len(tri))
    p, speed, tri = merge(p, speed, tri)
    data, lo, hi = block(p, speed, tri)
    if len(p):
        all_lo, all_hi = np.minimum(all_lo, lo), np.maximum(all_hi, hi)
    table.append((len(data), len(p), len(tri), lo, hi))
    blocks.append(data)
    print(f"FRAME {index + 1}/{len(frames)} at {frame:.2f}: {source[0]} v {source[1]} t -> "
          f"{len(p)} v {len(tri)} t, {len(data) / 1e6:.2f} MB, {time.time() - started:.0f} s", flush=True)

header = 8 + 4 + 4 + 24 + 4
entry = 8 + 4 + 4 + 4 + 24
offset = header + entry * len(table)
with open(out + ".part", "wb") as f:
    f.write(b"BRTGEOC1")
    f.write(struct.pack("<If", len(table), fps / step))
    f.write(struct.pack("<6f", *all_lo, *all_hi))
    f.write(struct.pack("<f", SPEED))
    for length, vertices, triangles, lo, hi in table:
        f.write(struct.pack("<QIII6f", offset, length, vertices, triangles, *lo, *hi))
        offset += length
    for data in blocks:
        f.write(data)
import os
os.replace(out + ".part", out)
print("DONE", json.dumps({"frames": len(table), "bytes": offset, "fps": fps / step,
                          "min": list(map(float, all_lo)), "max": list(map(float, all_hi)),
                          "most_triangles": max(t[2] for t in table)}), flush=True)
