"""parse -> write every entity and compare with original payload bytes."""
import sys, pickle, collections
from . import parse, write
sf = pickle.load(open(sys.argv[1], "rb"))
bad = collections.defaultdict(list)
ok = collections.Counter()
for i, e in enumerate(sf.entities):
    out = write.write(parse.parse(e))
    if out == e.data:
        ok[e.type] += 1
    else:
        diff = next((j for j in range(min(len(out), len(e.data))) if out[j] != e.data[j]), None)
        bad[e.type].append((i, len(out), len(e.data), diff))
print("identical:", dict(ok))
for t, l in bad.items(): print("DIFF", t, len(l), l[:5])
