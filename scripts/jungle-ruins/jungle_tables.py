# Jungle Ruins' point instancers as scatter tables for bevy_render_scatter
# (its docs/scatter.md has the format).
#
#   python jungle_tables.py <instancers.npz> <prototypes.json> <out_dir>
#
# instancers.npz is jungle_dump.py's: every copy the scene places.
# prototypes.json is jungle_prototypes.py's: the meshes they are copies of,
# with their levels of detail.
#
# A table holds every copy of the kinds in one prototypes file, sorted into
# cells. Nothing is left out, thinned or given a level here: what is drawn
# of a table is the engine's to decide as it runs. The one number chosen is
# the side of a cell, by rule: four times the middle copy's bounding radius,
# as a power of two between 4 and 32 metres.
import sys, os, json, struct
import numpy as np

instancers, prototypes, out = sys.argv[1], sys.argv[2], sys.argv[3]
os.makedirs(out, exist_ok=True)
found = np.load(instancers)
by_kind = {}
for key in found.files:
    by_kind.setdefault(key.split("/")[1], []).append(found[key])

summary = {}
for stem, kinds in sorted(json.load(open(prototypes)).items()):
    names = sorted(kinds)
    copies = [np.concatenate(by_kind[name]) for name in names]
    reach = np.concatenate([c[:, 7] * kinds[name]["radius"] for name, c in zip(names, copies)])
    cell = float(min(32.0, max(4.0, 2.0 ** round(np.log2(4.0 * float(np.median(reach)))))))
    runs, rows, first = [], [], 0
    for index, rows_of in enumerate(copies):
        cx = np.floor(rows_of[:, 0] / cell).astype(np.int64)
        cz = np.floor(rows_of[:, 2] / cell).astype(np.int64)
        order = np.lexsort((cz, cx))
        rows_of, cx, cz = rows_of[order], cx[order], cz[order]
        starts = np.flatnonzero(np.r_[True, (cx[1:] != cx[:-1]) | (cz[1:] != cz[:-1])])
        counts = np.diff(np.r_[starts, len(rows_of)])
        for start, count in zip(starts, counts):
            runs.append((int(cx[start]), int(cz[start]), index, first + int(start), int(count)))
        rows.append(rows_of)
        first += len(rows_of)
    target = os.path.join(out, stem + ".scatter")
    with open(target, "wb") as f:
        f.write(b"BRTSCAT2")
        f.write(struct.pack("<fIII", cell, len(names), len(runs), first))
        for name in names:
            raw = name.encode("utf-8")
            levels = kinds[name]["levels"]
            f.write(struct.pack("<H", len(raw)) + raw)
            f.write(struct.pack("<fH", kinds[name]["radius"], len(levels)))
            for level in levels:
                raw = level["mesh"].encode("utf-8")
                f.write(struct.pack("<H", len(raw)) + raw + struct.pack("<I", level["triangles"]))
        f.write(np.array(runs, dtype="<i4").tobytes())
        for rows_of in rows:
            f.write(rows_of.astype("<f4").tobytes())
    summary[stem] = {"kinds": len(names), "copies": first, "runs": len(runs), "cell_metres": cell,
                     "megabytes": round(os.path.getsize(target) / 1e6, 1)}
    print("TABLE", stem, summary[stem], flush=True)
json.dump(summary, open(os.path.join(out, "tables.json"), "w"), indent=1)
print("DONE", sum(entry["copies"] for entry in summary.values()), "copies", flush=True)
for stem in summary:
    print(f'\n[[scatter]]\ntable = "scatter/{stem}.scatter"\nprototypes = "protos/{stem}.glb"')
