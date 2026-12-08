"""T3: self-contained map (terrain data local) + GDM edit: 64x64 m square set to GroundType 'Cultivated' near the tall silo."""
import sys, os, re, shutil, numpy as np
import xml.etree.ElementTree as ET
sys.path.insert(0, os.path.dirname(__file__))
from terrain import gdm

SRC_I3D = os.path.join('..', 'mapUS.i3d')
DST = os.path.abspath(os.path.join('..', 'tests', 'T3_localTerrain_cultivatedSquare'))
os.makedirs(DST, exist_ok=True)
txt = open(SRC_I3D, encoding='iso-8859-1').read()
n = len(re.findall(r'\$data/maps/mapUS/data/', txt))
txt = txt.replace('$data/maps/mapUS/data/', 'data/')
open(os.path.join(DST, 'mapUS.i3d'), 'w', encoding='iso-8859-1', newline='').write(txt)
print('rewrote', n, 'paths; remaining $data/maps/mapUS/data:', txt.count('$data/maps/mapUS/data'))
shutil.copyfile(os.path.join('..', 'mapUS.i3d.shapes'), os.path.join(DST, 'mapUS.i3d.shapes'))
if not os.path.exists(os.path.join(DST, 'data')):
    shutil.copytree(os.path.join('..', 'samples', 'mapUS', 'data'), os.path.join(DST, 'data'))

# world position of silo node (walk transforms; rotation ignored for position of child offsets is approximate)
root = ET.parse(SRC_I3D).getroot()
def find(node, path):
    for ch in node:
        t = [float(v) for v in ch.get('translation', '0 0 0').split()]
        if ch.get('name') == 'sunflowerPaintedSiloLOD0':
            return path + [(ch.tag, ch.get('name'), t, ch.get('rotation'))]
        r = find(ch, path + [(ch.tag, ch.get('name'), t, ch.get('rotation'))])
        if r: return r
scene = root.find('Scene')
chain = find(scene, [])
for c in chain: print('  ', c)

# ground density map: use terrainDetail channels 0..3 = GroundType
grp = [ (o.get('value'), o.get('name')) for o in root.iter('DetailLayer') if o.get('name') == 'terrainDetail' for g in o.iter('Group') if g.get('name') == 'GroundType' for o in g.iter('Option')]
print('GroundType options:', grp)
