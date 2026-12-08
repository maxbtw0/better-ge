import sys, os, collections, time
sys.path.insert(0, os.path.dirname(__file__))
from terrain import gdm
files = [os.path.join(r, f) for r, _, fs in os.walk(sys.argv[1]) for f in fs if f.endswith('.gdm')]
print('gdm files', len(files))
ok = 0
for p in files:
    d = open(p, 'rb').read(); t = time.time()
    try:
        h, planes, blocks = gdm.decode(d)
        e = gdm.encode(h, planes)
        same = e == d; ok += same
        rel = os.path.relpath(p, sys.argv[1])
        info = {k: h[k] for k in ('magic', 'dim', 'chunk', 'byte10', 'channels', 'ranges', 'typeIndexChannels', 'bounds')}
        if not same:
            # find first differing block
            pos = h['dataStart']; first = None
            for c in range(planes[0].shape[0]):
                for r in range(len(planes)):
                    eb = gdm.encode_block(planes[r][c], gdm.range_widths(h)[r], h['byte10'])
                    bd, pc = d[pos], d[pos+1]; L = 2 + 2*pc + (h['chunk']**2*bd//8 if bd else 0)
                    if d[pos:pos+L] != eb and first is None:
                        u = sorted(set(planes[r][c].tolist()))
                        first = (c, r, 'orig', d[pos:pos+2+2*pc].hex(), 'mine', eb[:2+2*min(eb[1],8)].hex(), 'uniq', u[:12], len(u))
                    pos += L
                if first: break
            print('DIFF', rel, info, 'consumed', h['consumed'], len(d), first)
        else:
            print('OK  ', rel, info, f'{time.time()-t:.1f}s')
    except Exception as ex:
        print('ERR ', p, repr(ex))
print('identical', ok, '/', len(files))
