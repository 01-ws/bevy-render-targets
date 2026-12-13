# Takes the Blender library and the textures out of Intel's Jungle Ruins archive (python -I).
import sys, zipfile, os, shutil
src, out = sys.argv[1], sys.argv[2]
want = ('JungleRuins/Blender/Demo Library/', 'JungleRuins/textures/', 'JungleRuins/Render_Cover.png', 'JungleRuins/Render_Main_0.png')
n = 0
with zipfile.ZipFile(src) as z:
    for info in z.infolist():
        if info.is_dir() or not info.filename.startswith(want):
            continue
        target = os.path.normpath(os.path.join(out, info.filename))
        if not target.startswith(os.path.normpath(out)):
            raise SystemExit('unsafe path ' + info.filename)
        if os.path.exists(target) and os.path.getsize(target) == info.file_size:
            continue
        os.makedirs(os.path.dirname(target), exist_ok=True)
        with z.open(info) as f, open(target + '.part', 'wb') as o:
            shutil.copyfileobj(f, o, 16 << 20)
        os.replace(target + '.part', target)
        n += 1
print('extracted', n, 'files')
