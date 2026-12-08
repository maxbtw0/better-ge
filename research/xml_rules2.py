import sys, os, collections
sys.path.insert(0, os.path.dirname(__file__))
from i3dxml import doc as X
files = [os.path.join(r, f) for r, _, fs in os.walk(sys.argv[1]) for f in fs if f.endswith('.i3d')]
trans = collections.defaultdict(collections.Counter); emptyopen = collections.Counter(); emptytext = collections.Counter()
for p in files:
    d = X.load(p); ex = next(d.iter('Export'), None)
    if ex is None or ex.get('program') != 'GIANTS Editor 64bit' or not ex.get('version', '').startswith('10.'): continue
    prev = 'START'
    for c in d.root.children:
        if isinstance(c, X.Text): t = c.raw
        else: trans[(prev, c.tag)][t.count('\n')] += 1; prev = c.tag
    trans[(prev, 'END')][t.count('\n')] += 1
    for e in d.iter():
        if not e.elements and not e.selfclose:
            emptyopen[e.tag] += 1; emptytext[(e.tag, ''.join(c.raw for c in e.children))] += 1
for k, v in sorted(trans.items()): print(k, dict(v))
print('empty but open/close:', emptyopen); print(emptytext.most_common(10))
