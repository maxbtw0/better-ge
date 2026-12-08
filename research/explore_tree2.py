import sys, struct
sys.path.insert(0, '.')
from i3dshapes import container, parse
sf = container.load(sys.argv[1])
e = sf.entities[2]
r = parse.R(e.data); parse.part_header(r)
corners, nsub, nvert, opts = r.u32(), r.u32(), r.u32(), r.u32(); vtx = r.f32()
print("opts", hex(opts))
subs = [(r.u32(), r.u32(), r.u32(), r.u32(), r.f32()) for _ in range(nsub)]
print(subs[:4], subs[-2:])
print("sum nv", sum(s[1] for s in subs), "sum ni", sum(s[3] for s in subs))
p = r.p; d = e.data[p:p+128]
print("after subsets @", p, d.hex())
print(list(struct.unpack('<32I', d)))
s4 = parse.parse(sf.entities[0])
t = s4['tail']; print("type4 opts", hex(s4['opts']), "nvert", len(s4['pos']), "attach", [(a['flags'], len(a['data'])) for a in s4['attachments']], "tail", len(t))
print(list(struct.unpack('<32I', t[:128]))); print([round(x,3) for x in struct.unpack('<32f', t[:128])])
