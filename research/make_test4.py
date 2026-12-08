"""T4 = T3 + fruits GDM edit: wheat harvest-ready square + sunflower square next to the cultivated square."""
import sys, os, shutil, numpy as np
sys.path.insert(0, os.path.dirname(__file__))
from terrain import gdm
T3 = os.path.join('..', 'tests', 'T3_localTerrain_cultivatedSquare')
T4 = os.path.join('..', 'tests', 'T4_fruits_wheatAndSunflower')
if not os.path.exists(T4):
    shutil.copytree(T3, T4)
src = open(os.path.join('..', 'samples', 'mapUS', 'data', 'densityMap_fruits.gdm'), 'rb').read()
h, planes, _ = gdm.decode(src); img = gdm.to_image(h, planes)
assert gdm.encode(h, gdm.from_image(h, img)) == src
WHEAT, SUNFLOWER = 7, 13          # 1-based position in <FoliageMultiLayer> FoliageType list
def val(t, state): return t | (state << 6)
# cultivated square in T3: px x 180..372, y 851..1043 -> put fruit squares inside it (west / east half)
img[880:1010, 200:270] = val(WHEAT, 8)       # wheat state 8 = harvestReady (xml comment '0 0 0 1')
img[880:1010, 290:360] = val(SUNFLOWER, 7)   # sunflower state 7 (as used on the map)
open(os.path.join(T4, 'data', 'densityMap_fruits.gdm'), 'wb').write(gdm.encode(h, gdm.from_image(h, img)))
print('ok')
