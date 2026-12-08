"""Per tag: is there one global attribute order consistent with every file? Build it (topological sort)."""
import sys, os, collections, json
sys.path.insert(0, os.path.dirname(__file__))
from i3dxml import doc as X
files = [os.path.join(r, f) for r, _, fs in os.walk(sys.argv[1]) for f in fs if f.endswith('.i3d')]
seqs = collections.defaultdict(collections.Counter); freq = collections.defaultdict(collections.Counter); count = collections.Counter()
only = sys.argv[3] if len(sys.argv) > 3 else None
for p in files:
    d = X.load(p); ex = next(d.iter('Export'), None)
    if only and (ex is None or ex.get('program') != 'GIANTS Editor 64bit' or not ex.get('version', '').startswith(only)): continue
    for e in d.iter():
        names = tuple(a[1] for a in e.attrs); seqs[e.tag][names] += 1; count[e.tag] += 1
        for n in names: freq[e.tag][n] += 1
orders = {}; conflicts = {}
for tag, ss in seqs.items():
    succ = collections.defaultdict(set); nodes = set()
    for s in ss:
        nodes |= set(s)
        for a, b in zip(s, s[1:]): succ[a].add(b)
    indeg = collections.Counter(b for a in succ for b in succ[a])
    ready = sorted([n for n in nodes if indeg[n] == 0], key=lambda n: -freq[tag][n]); out = []
    while ready:
        n = ready.pop(0); out.append(n)
        for b in sorted(succ[n]):
            indeg[b] -= 1
            if indeg[b] == 0: ready.append(b)
    if len(out) != len(nodes): conflicts[tag] = sorted(nodes - set(out))
    orders[tag] = out
json.dump({'order': orders, 'count': count, 'freq': freq}, open(sys.argv[2], 'w'), indent=1)
print('tags', len(orders), 'with order conflicts:', conflicts)
for t in ('Shape', 'TransformGroup', 'ReferenceNode', 'Light', 'Material', 'File'):
    print(t, count[t], orders[t])
