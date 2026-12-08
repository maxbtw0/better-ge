import sys, os, pickle, collections
sys.path.insert(0, os.path.dirname(__file__))
from i3dxml import doc as X
from i3dshapes import parse
sf = pickle.load(open(sys.argv[1], 'rb'))
tris = {}; verts = {}
for e in sf.entities:
    if e.type == 1:
        s = parse.parse(e); tris[s['id']] = len(s['indices']) // 3; verts[s['id']] = len(s['pos'])
d = X.load(os.path.join('..', 'mapUS.i3d'))
tot = 0; inst = 0; lod_hidden = 0; nonrender = 0
for el in d.iter('Shape'):
    sid = int(el.get('shapeId'))
    if sid not in tris: continue
    inst += 1; tot += tris[sid]
    if el.get('nonRenderable') == 'true': nonrender += tris[sid]
uniq = sum(tris.values())
refs = collections.Counter(el.get('referenceId') for el in d.iter('ReferenceNode'))
print(f'unique meshes {len(tris)}  unique tris {uniq/1e6:.2f} M  unique verts {sum(verts.values())/1e6:.2f} M')
print(f'shape instances {inst}  instanced tris {tot/1e6:.1f} M  (nonRenderable/collision {nonrender/1e6:.1f} M)')
print(f'ReferenceNodes {sum(refs.values())} -> {len(refs)} distinct referenced files (trees, placeables...) - not counted above')
