import sys, os, filecmp, hashlib, numpy as np
sys.path.insert(0, os.path.dirname(__file__))
from terrain import gdm
SAMPLES = os.path.join('..', 'samples', 'mapUS', 'data'); OUT = sys.argv[1]; os.makedirs(OUT, exist_ok=True)
def load(p): return open(p, 'rb').read()
# regenerate our ground (T3/T4) and fruits (T4)
h, pl, _ = gdm.decode(load(os.path.join(SAMPLES, 'densityMap_ground.gdm'))); img = gdm.to_image(h, pl)
img[851:1043, 180:372] = (img[851:1043, 180:372] & ~np.uint32(0xF)) | 2
ground = gdm.encode(h, gdm.from_image(h, img))
h, pl, _ = gdm.decode(load(os.path.join(SAMPLES, 'densityMap_fruits.gdm'))); img = gdm.to_image(h, pl)
img[880:1010, 200:270] = 7 | (8 << 6); img[880:1010, 290:360] = 13 | (7 << 6)
fruits = gdm.encode(h, gdm.from_image(h, img))
for t, ours in (('T3_localTerrain_cultivatedSquare', {'densityMap_ground.gdm': ground}),
                ('T4_fruits_wheatAndSunflower', {'densityMap_ground.gdm': ground, 'densityMap_fruits.gdm': fruits})):
    d = os.path.join('..', 'tests', t, 'data'); same = []; diff = []
    for f in sorted(os.listdir(SAMPLES)):
        p = os.path.join(d, f)
        if os.path.isdir(p) or not os.path.exists(p): continue
        ref = ours.get(f, load(os.path.join(SAMPLES, f)))
        (same if load(p) == ref else diff).append(f)
    print(t, 'identical:', len(same), 'different:', diff)
    for f in diff:
        a, b = load(os.path.join(d, f)), ours.get(f, load(os.path.join(SAMPLES, f)))
        if f.endswith('.gdm'):
            ha, pa, _ = gdm.decode(a); hb, pb, _ = gdm.decode(b)
            ia, ib = gdm.to_image(ha, pa), gdm.to_image(hb, pb)
            ys, xs = np.nonzero(ia != ib)
            print('   ', f, 'sizes', len(a), len(b), 'pixel diffs', len(ys), (ys.min(), ys.max(), xs.min(), xs.max()) if len(ys) else '',
                  'GE values', np.unique(ia[ys, xs])[:10] if len(ys) else '', 'ours', np.unique(ib[ys, xs])[:10] if len(ys) else '')
            if len(ys) == 0:
                j = next(k for k in range(min(len(a), len(b))) if a[k] != b[k]); print('     first byte diff at', j, a[j-8:j+8].hex(), b[j-8:j+8].hex())
# caches vs original
for c in ('lod.type', 'nmap', 'occluders'):
    orig = load(os.path.join('..', f'mapUS.i3d.terrain.{c}.cache'))
    for t in ('T3_localTerrain_cultivatedSquare', 'T4_fruits_wheatAndSunflower'):
        x = load(os.path.join('..', 'tests', t, f'mapUS.i3d.terrain.{c}.cache'))
        nd = sum(1 for i in range(0, min(len(x), len(orig)), 4096) if x[i:i+4096] != orig[i:i+4096])
        print('cache', c, t, 'identical' if x == orig else f'differs ({nd} 4k-blocks)')
