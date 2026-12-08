import sys, pickle, collections, struct
sys.path.insert(0, '.')
from i3dshapes import parse
sf = pickle.load(open(sys.argv[1], "rb"))
seen = collections.Counter()
for i, e in enumerate(sf.entities):
    if e.type != 1: continue
    s = parse.parse(e)
    for a in s["attachments"]:
        k = a["flags"]
        seen[k] += 1
        if seen[k] <= 4:
            d = a["data"]
            print(f"#{i} id={s['id']} {s['name']!r} nvert={len(s['pos'])} ntri={len(s['indices'])//3} flags={k} floats={a['floats']} len={len(d)}")
            print("   u32:", list(struct.unpack('<8I', d[:32])) if len(d) >= 32 else d.hex())
            print("   f32:", [round(x, 3) for x in struct.unpack('<8f', d[:32])] if len(d) >= 32 else '')
            print("   hex:", d[:64].hex())
# navmesh
for i, e in enumerate(sf.entities):
    if e.type != 3: continue
    r = parse.R(e.data); name, id_ = parse.part_header(r)
    print(f"NAV #{i} {name} id={id_} len={len(e.data)}")
    print("   f32:", [round(x, 3) for x in struct.unpack('<16f', e.data[r.p:r.p+64])])
    print("   u32:", list(struct.unpack('<16I', e.data[r.p:r.p+64])))
