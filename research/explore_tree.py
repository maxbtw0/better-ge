import sys, struct
sys.path.insert(0, '.')
from i3dshapes import container, parse
sf = container.load(sys.argv[1])
for i, e in enumerate(sf.entities):
    r = parse.R(e.data); n, id_ = parse.part_header(r)
    print(i, "type", e.type, n, "id", id_, "len", len(e.data), "hdr_end", r.p)
    if e.type in (4, 5):
        d = e.data[r.p:r.p+96]
        print("   u32", list(struct.unpack('<24I', d)))
        print("   f32", [round(x, 3) for x in struct.unpack('<24f', d)])
