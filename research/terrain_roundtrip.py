import sys, os, collections
sys.path.insert(0, os.path.dirname(__file__))
from terrain import grle
files = [os.path.join(r, f) for r, _, fs in os.walk(sys.argv[1]) for f in fs if f.endswith('.grle')]
ok = 0; bad = []
for p in files:
    d = open(p, 'rb').read()
    try:
        img, h = grle.decode(d)
        e = grle.encode(img, h['version'], h['channels'])
        if e == d: ok += 1
        else:
            j = next((k for k in range(min(len(e), len(d))) if e[k] != d[k]), None)
            bad.append((os.path.relpath(p, sys.argv[1]), len(d), len(e), j, h, d[j-6:j+6].hex() if j else '', e[j-6:j+6].hex() if j else ''))
    except Exception as ex:
        bad.append((os.path.relpath(p, sys.argv[1]), repr(ex)))
print('grle files', len(files), 'identical', ok)
for b in bad[:8]: print('  ', b)
