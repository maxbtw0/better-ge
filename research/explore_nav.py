import sys, struct
sys.path.insert(0, '.')
from i3dshapes import container, parse
for path in sys.argv[1:]:
    sf = container.load(path)
    for e in sf.entities:
        if e.type != 3: continue
        r = parse.R(e.data); n, i = parse.part_header(r); t = e.data[r.p:]
        print(path.split('/')[-2], n, "v", sf.version, "len", len(t))
        k = len(t) // 4
        u = struct.unpack('<%dI' % k, t[:4*k]); f = struct.unpack('<%df' % k, t[:4*k])
        for j in range(min(k, 80)):
            print(f"   {j*4:4d} {u[j]:11d} {f[j]:12.5g}  {struct.unpack_from('<HH', t, j*4)}")
