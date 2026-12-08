"""Relate FoliageMultiLayer definitions in the i3d to GDM contents and foliage xml states."""
import sys, os, re, collections, numpy as np
import xml.etree.ElementTree as ET
sys.path.insert(0, os.path.dirname(__file__))
from terrain import gdm
FS = sys.argv[1]; I3D = os.path.join('..', 'mapUS.i3d'); DATA = os.path.join('..', 'samples', 'mapUS', 'data')
root = ET.parse(I3D).getroot()
files = {f.get('fileId'): f.get('filename') for f in root.iter('File')}
def resolve(p): return p.replace('$data', os.path.join(FS, 'data'))

def states(xmlpath):
    t = ET.parse(resolve(xmlpath)).getroot()
    out = []
    for fl in t.iter('foliageLayer'):
        out.append((fl.get('densityMapChannelOffset'), fl.get('numDensityMapChannels'), [s.get('name') for s in fl.iter('foliageState')]))
    return out

for ml in root.iter('FoliageMultiLayer'):
    fid = ml.get('densityMapId'); fn = files[fid]
    nch, nti = int(ml.get('numChannels')), int(ml.get('numTypeIndexChannels'))
    gpath = os.path.join(DATA, os.path.basename(fn).replace('.png', '.gdm'))
    h, planes, _ = gdm.decode(open(gpath, 'rb').read())
    img = gdm.to_image(h, planes)
    print(f"\n=== FoliageMultiLayer densityMapId={fid} -> {fn}  (on disk: {os.path.basename(gpath)})")
    print(f"    i3d: numChannels={nch} numTypeIndexChannels={nti} compressionChannels={ml.get('compressionChannels')}")
    print(f"    gdm: channels={h['channels']} typeIndexChannels={h['typeIndexChannels']} bounds={h['bounds']} dim={h['dim']}")
    types = list(ml.iter('FoliageType'))
    ti = img & ((1 << nti) - 1) if nti else np.where(img > 0, 1, 0)
    st = img >> nti
    cnt = collections.Counter(ti[ti > 0].tolist()) if nti else {1: int((img > 0).sum())}
    for k, ft in enumerate(types, start=1):
        sts = states(files[ft.get('foliageXmlId')])
        used = np.unique(st[ti == k]).tolist() if cnt.get(k) else []
        nstates = sum(len(s[2]) for s in sts)
        print(f"    typeIndex {k:2d} {ft.get('name'):15s} pixels={cnt.get(k, 0):9d} usedStates={used}  xml: layers(offset,channels)={[(s[0], s[1]) for s in sts]} nStates={nstates}")
    extra = sorted(set(cnt) - set(range(1, len(types) + 1)))
    if extra: print("    !! type indices without FoliageType:", extra)

# also: how are info layers / detail layers referenced
for tag in ('InfoLayer', 'DetailLayer'):
    for e in root.iter(tag):
        fid = e.get('fileId') or e.get('densityMapId'); print(tag, e.get('name'), '->', files.get(fid))
