"""T1 failed (seed 0 -> every shape 'not found'). Split into separate experiments."""
import sys, os, shutil, pickle, numpy as np
sys.path.insert(0, '.')
from i3dshapes import parse, write, container
sf = pickle.load(open(sys.argv[1], "rb"))
ROOT = os.path.abspath(os.path.join('..', 'tests'))

def out(name, ents, seed, plain=False):
    d = os.path.join(ROOT, name); os.makedirs(d, exist_ok=True)
    shutil.copyfile(os.path.join('..', 'mapUS.i3d'), os.path.join(d, 'mapUS.i3d'))
    container.save(container.ShapesFile(sf.version, seed, ents), os.path.join(d, 'mapUS.i3d.shapes'), plain)
    print('wrote', d)

tall = []
for e in sf.entities:
    if e.type == 1:
        s = parse.parse(e)
        if s['id'] == 2781:
            s['pos'] = s['pos'].copy(); s['pos'][:, 1] *= 2.0
            n = s['normals'].astype(np.float64) * np.array([1, .5, 1]); n /= np.linalg.norm(n, axis=1, keepdims=True)
            s['normals'] = n.astype(np.float32)
            p = s['pos'].astype(np.float64); c = (p.min(0) + p.max(0)) / 2
            s['bv'] = (*c.tolist(), float(np.linalg.norm(p - c, axis=1).max()))
            e = container.Entity(e.type, write.write(s))
    tall.append(e)
out('T1a_tallSilo_seed207', tall, sf.seed)
out('T1b_unchanged_seed1', sf.entities, 1)
out('T1c_unchanged_seed0_plain', sf.entities, 0, plain=True)
