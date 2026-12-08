import sys, pickle, collections
sys.path.insert(0, '.')
from i3dshapes import parse
sf = pickle.load(open(sys.argv[1], "rb"))
c = collections.Counter(parse.parse(e)['vtxCompression'] for e in sf.entities if e.type == 1)
print(c.most_common(10))
