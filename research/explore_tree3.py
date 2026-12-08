import sys, struct
sys.path.insert(0, '.')
from i3dshapes import container, parse
sf = container.load(sys.argv[1])
for idx in map(int, sys.argv[2:]):
    e = sf.entities[idx]
    d = bytearray(e.data)
    # parse mesh with a fake empty attachment section: find attach offset by parsing with tail trap
    try:
        s = parse.parse(e)
        off = s['attach_offset']
    except Exception as ex:
        # recompute offset by parsing a truncated copy
        import i3dshapes.parse as P
        r = P.R(e.data); P.part_header(r)
        bv = e.type != 5
        if bv: r.bytes(16)
        c, ns, nv, o = r.u32(), r.u32(), r.u32(), r.u32(); r.f32()
        nuv = bin(o & 0x1e).count('1')
        r.bytes(ns * (16 + 4 * nuv))
        for _ in range(ns): n = r.u16(); r.bytes(n); r.align(2)
        r.align(4)
        r.bytes(c * (4 if nv > 65536 else 2)); r.align(4)
        per = 12 + (12 if o & 1 else 0) + (16 if o & 0x80 else 0) + 8 * nuv + (16 if o & 0x20 else 0) + (4 if o & 0x200 else 0)
        r.bytes(nv * per)
        off = r.p
        s = {'name': '?', 'opts': o}
    t = e.data[off:]
    print("entity", idx, "type", e.type, "opts", hex(s['opts']), "rest", len(t))
    n = len(t) // 4
    u = struct.unpack('<%dI' % min(n, 60), t[:4 * min(n, 60)]); f = struct.unpack('<%df' % min(n, 60), t[:4 * min(n, 60)])
    for i in range(0, len(u), 10): print("  ", u[i:i+10]); print("  ", [round(x, 3) for x in f[i:i+10]])
