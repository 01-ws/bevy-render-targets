# Puts right what Blender's glTF exporter writes for this scene's materials,
# in a .glb, in place (python -I fix_glb.py a.glb b.glb ...):
#
# - a material whose alpha is wired is written BLEND, whatever its blend
#   mode: leaves become cut-outs (MASK);
# - a leaf's translucency is written as KHR_materials_transmission at 1,
#   which a renderer reads as glass: it is taken out;
# - everything is written double-sided: what is opaque is made one-sided,
#   so that its back faces are not drawn.
import sys, json, struct

def fix(path):
    data = open(path, "rb").read()
    length = struct.unpack("<I", data[12:16])[0]
    doc = json.loads(data[20:20 + length])
    rest = data[20 + length:]
    done = {"cut out": 0, "transmission out": 0, "one-sided": 0}
    for material in doc.get("materials", []):
        if material.get("alphaMode") == "BLEND":
            material["alphaMode"] = "MASK"
            material["alphaCutoff"] = 0.5
            done["cut out"] += 1
        extensions = material.get("extensions", {})
        for name in ("KHR_materials_transmission", "KHR_materials_volume", "KHR_materials_ior"):
            if extensions.pop(name, None) is not None and name == "KHR_materials_transmission":
                done["transmission out"] += 1
        if not extensions:
            material.pop("extensions", None)
        if material.get("alphaMode", "OPAQUE") == "OPAQUE" and material.get("doubleSided"):
            material["doubleSided"] = False
            done["one-sided"] += 1
    used = [name for name in doc.get("extensionsUsed", [])
            if name not in ("KHR_materials_transmission", "KHR_materials_volume", "KHR_materials_ior")]
    if used:
        doc["extensionsUsed"] = used
    else:
        doc.pop("extensionsUsed", None)
    text = json.dumps(doc, separators=(",", ":")).encode("utf-8")
    text += b" " * (-len(text) % 4)
    with open(path, "wb") as f:
        f.write(data[:8] + struct.pack("<I", 12 + 8 + len(text) + len(rest)))
        f.write(struct.pack("<I", len(text)) + b"JSON" + text + rest)
    return done

if __name__ == "__main__":
    for path in sys.argv[1:]:
        print(path, fix(path))
