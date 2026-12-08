"""Build GE validation maps under ../tests/."""
import sys, os, shutil, pickle, numpy as np
sys.path.insert(0, '.')
from i3dshapes import parse, write, container

sf = pickle.load(open(sys.argv[1], "rb"))
ROOT = os.path.abspath(os.path.join('..', 'tests'))

def bsphere_check(s):
    p = s['pos'].astype(np.float64)
    c = np.array(s['bv'][:3]); r = s['bv'][3]
    mn, mx = p.min(0), p.max(0)
    return dict(bv=[round(x, 4) for x in s['bv']], aabb_center=np.round((mn + mx) / 2, 4).tolist(),
                maxdist_from_bv_center=round(float(np.linalg.norm(p - c, axis=1).max()), 4),
                half_aabb_diag=round(float(np.linalg.norm(mx - mn) / 2), 4))

def out(name, ents, seed):
    d = os.path.join(ROOT, name); os.makedirs(d, exist_ok=True)
    shutil.copyfile(os.path.join('..', 'mapUS.i3d'), os.path.join(d, 'mapUS.i3d'))
    container.save(container.ShapesFile(sf.version, seed, ents), os.path.join(d, 'mapUS.i3d.shapes'))
    print('wrote', d)

# bounding volume semantics on a few shapes
for e in sf.entities[:2000:400]:
    if e.type == 1:
        s = parse.parse(e); print(s['name'], bsphere_check(s))

# T1: new seed 0 + silo (shapeId 2781) twice as tall
ents = []
for e in sf.entities:
    if e.type == 1:
        s = parse.parse(e)
        if s['id'] == 2781:
            print('before', bsphere_check(s))
            s['pos'] = s['pos'].copy(); s['pos'][:, 1] *= 2.0
            # normals: scaling y by 2 -> normal transform diag(1, .5, 1), renormalize
            if 'normals' in s:
                n = s['normals'].astype(np.float64) * np.array([1, .5, 1]); n /= np.linalg.norm(n, axis=1, keepdims=True)
                s['normals'] = n.astype(np.float32)
            p = s['pos'].astype(np.float64); c = (p.min(0) + p.max(0)) / 2
            s['bv'] = (*c.tolist(), float(np.linalg.norm(p - c, axis=1).max()))
            print('after ', bsphere_check(s))
            e = container.Entity(e.type, write.write(s))
    ents.append(e)
out('T1_seed0_tallSilo', ents, 0)

# T2: strip all collision attachments (tm/cm)
ents = []; n = 0
for e in sf.entities:
    if e.type == 1:
        s = parse.parse(e)
        if s['attachments']:
            n += 1; s['attachments'] = []
            e = container.Entity(e.type, write.write(s))
    ents.append(e)
print('stripped attachments from', n, 'shapes')
out('T2_noCollisionAttachments', ents, sf.seed)
