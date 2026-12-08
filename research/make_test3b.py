import sys, os, numpy as np
sys.path.insert(0, os.path.dirname(__file__))
from terrain import gdm
P = os.path.join('..', 'tests', 'T3_localTerrain_cultivatedSquare', 'data', 'densityMap_ground.gdm')
src = open(os.path.join('..', 'samples', 'mapUS', 'data', 'densityMap_ground.gdm'), 'rb').read()
h, planes, _ = gdm.decode(src)
img = gdm.to_image(h, planes)
assert gdm.encode(h, gdm.from_image(h, img)) == src, 'image roundtrip broken'
silo = (-885.6, -550.4)
px, py = int((silo[0] + 1024) * 2), int((silo[1] + 1024) * 2)
x0, x1, y0, y1 = px - 96, px + 96, py - 96, py + 96
print('square px', x0, x1, y0, y1, 'before values', np.unique(img[y0:y1, x0:x1] & 0xF, return_counts=True))
img[y0:y1, x0:x1] = (img[y0:y1, x0:x1] & ~np.uint32(0xF)) | 2
open(P, 'wb').write(gdm.encode(h, gdm.from_image(h, img)))
h2, pl2, _ = gdm.decode(open(P, 'rb').read())
print('verify', np.unique(gdm.to_image(h2, pl2)[y0:y1, x0:x1] & 0xF), 'size', len(src), '->', os.path.getsize(P))
