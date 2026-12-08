"""Load a .i3d.shapes, re-encrypt it and compare byte-for-byte."""
import sys, time, hashlib, collections
from . import container

path = sys.argv[1]
t0 = time.time()
sf = container.load(path)
t1 = time.time()
types = collections.Counter(e.type for e in sf.entities)
print(f"version={sf.version} seed={sf.seed} entities={len(sf.entities)} types={dict(types)} load={t1-t0:.1f}s")
out = container.dumps(sf)
orig = open(path, "rb").read()
print("roundtrip identical:", out == orig, hashlib.sha1(out).hexdigest()[:12], hashlib.sha1(orig).hexdigest()[:12], f"{time.time()-t1:.1f}s")
