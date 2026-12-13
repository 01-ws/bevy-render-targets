# Inside Blender (for pxr and numpy): every point instancer of Jungle Ruins,
# read once and kept as arrays, so that what is made of them need not read
# the USD again.
#
#   blender -b --factory-startup --python jungle_dump.py -- <JungleRuins/USD> <out.npz>
#
# One array for each prototype, a row a copy: position (metres, Y up, the
# authored camera at the origin), rotation (x, y, z, w), scale.
import sys, os
import numpy as np
from pxr import Usd, UsdGeom

args = sys.argv[sys.argv.index("--") + 1:]
root, out = args[0], args[1]
CAMERA = np.array([572.5, 766.5, 0.0])

found = {}
elements = os.path.join(root, "elements")
for folder in sorted(os.listdir(elements)):
    path = os.path.join(elements, folder)
    if not os.path.isdir(path):
        continue
    for name in sorted(n for n in os.listdir(path) if n.startswith("PI_")):
        stage = Usd.Stage.Open(os.path.join(path, name))
        for prim in stage.Traverse():
            if not prim.IsA(UsdGeom.PointInstancer):
                continue
            pi = UsdGeom.PointInstancer(prim)
            targets = pi.GetPrototypesRel().GetTargets()
            pos = pi.GetPositionsAttr().Get()
            if not pos:
                continue
            if len(targets) != 1:
                print("SKIPPED", folder, name, prim.GetPath(), len(targets), "prototypes", len(pos), "copies", flush=True)
                continue
            proto = targets[0].name
            p = np.array(pos, dtype=np.float64)
            xf = np.array(UsdGeom.Xformable(prim).ComputeLocalToWorldTransform(Usd.TimeCode.Default()))
            p = (np.c_[p, np.ones(len(p))] @ xf)[:, :3] / 100.0 - CAMERA
            ori = pi.GetOrientationsAttr().Get()
            if ori is not None and len(ori) == len(p):
                q = np.array([[o.GetReal(), *o.GetImaginary()] for o in ori], dtype=np.float64)
            else:
                q = np.tile([1.0, 0.0, 0.0, 0.0], (len(p), 1))
            sc = pi.GetScalesAttr().Get()
            s = (np.array(sc, dtype=np.float64).mean(axis=1) / 100.0) if sc is not None and len(sc) == len(p) else np.ones(len(p))
            # Z up to Y up: (x, y, z) -> (x, z, -y), and the same for the
            # rotation's axis.
            copies = np.stack([p[:, 0], p[:, 2], -p[:, 1], q[:, 1], q[:, 3], -q[:, 2], q[:, 0], s], axis=1).astype('<f4')
            found.setdefault(f"{folder}/{proto}", []).append(copies)
total = 0
arrays = {}
for key, parts in sorted(found.items()):
    a = np.concatenate(parts)
    arrays[key] = a
    total += len(a)
    print("PROTO", key, len(a), "x", round(float(a[:, 0].min())), round(float(a[:, 0].max())), "z", round(float(a[:, 2].min())), round(float(a[:, 2].max())), "scale", round(float(a[:, 7].min()), 2), round(float(a[:, 7].max()), 2), flush=True)
np.savez(out, **arrays)
print("DONE", total, "copies", len(arrays), "prototypes", flush=True)
