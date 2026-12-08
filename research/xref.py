import sys, pickle, re, collections
sys.path.insert(0, '.')
from i3dshapes import parse
sf = pickle.load(open(sys.argv[1], "rb"))
xml = open(sys.argv[2], encoding="latin-1").read()
m = re.search(r'<Shapes[^>]*>', xml); print(m.group(0))
uses = collections.Counter(re.findall(r'<Shape [^>]*?shapeId="(\d+)"', xml))
spl = re.findall(r'<[^>]*shapeId="(\d+)"', xml)
ids = {}
for e in sf.entities:
    r = parse.R(e.data); n, i = parse.part_header(r); ids[i] = (e.type, n)
allref = collections.Counter(spl)
print("entities:", len(ids), "distinct shapeIds referenced in xml:", len(allref))
print("referenced but missing in shapes:", [k for k in allref if int(k) not in ids][:10])
print("in shapes but unreferenced:", sum(1 for k in ids if str(k) not in allref))
print("tags w/ shapeId:", collections.Counter(re.findall(r'<(\w+) [^>]*shapeId=', xml)))
# candidates: type1 used once, nverts large, with node names
cands = []
for e in sf.entities:
    if e.type != 1: continue
    s = parse.parse(e)
    if uses[str(s['id'])] == 1 and not s['attachments'] and len(s['pos']) > 2000:
        node = re.search(r'<Shape [^>]*?name="([^"]*)"[^>]*?shapeId="%d"[^>]*>' % s['id'], xml)
        cands.append((len(s['pos']), s['id'], s['name'], node.group(1) if node else None, [round(x,1) for x in s['bv']]))
cands.sort(reverse=True)
for c in cands[:25]: print(c)
