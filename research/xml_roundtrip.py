import sys, os, time
from concurrent.futures import ProcessPoolExecutor
sys.path.insert(0, os.path.dirname(__file__))
from i3dxml import doc as X

def check(p):
    try:
        raw = open(p, 'rb').read()
        d = X.parse(raw.decode('iso-8859-1'))
        return p, X.write(d).encode('iso-8859-1') == raw, None
    except Exception as ex:
        return p, False, repr(ex)[:150]

if __name__ == '__main__':
    files = [os.path.join(r, f) for r, _, fs in os.walk(sys.argv[1]) for f in fs if f.endswith('.i3d')]
    t = time.time(); ok = 0; bad = []
    with ProcessPoolExecutor() as ex:
        for p, good, err in ex.map(check, files, chunksize=16):
            ok += good
            if not good: bad.append((os.path.relpath(p, sys.argv[1]), err))
    print(f'i3d files {len(files)} identical {ok} ({time.time()-t:.0f}s)')
    for b in bad[:10]: print('  ', b)
