import sys, os, collections, re
from concurrent.futures import ProcessPoolExecutor
sys.path.insert(0, os.path.dirname(__file__))
from i3dxml import doc as X, canonical as C

def info(p):
    d = X.load(p)
    ex = next(d.iter('Export'), None)
    prog = (ex.get('program'), ex.get('version')) if ex is not None else (None, None)
    tails = collections.Counter((e.tag, e.tail_ws) for e in d.iter() if e.selfclose and not e.children)
    return p, prog, tails

def check(args):
    p, table = args
    raw = open(p, 'rb').read().decode('iso-8859-1')
    out = C.write(X.parse(raw))
    if out == raw: return p, None
    j = next((k for k in range(min(len(out), len(raw))) if out[k] != raw[k]), min(len(out), len(raw)))
    return p, (j, raw[max(0, j-80):j+40], out[max(0, j-80):j+40])

if __name__ == '__main__':
    files = [os.path.join(r, f) for r, _, fs in os.walk(sys.argv[1]) for f in fs if f.endswith('.i3d')]
    progs = collections.Counter(); ge10 = []; tails = collections.defaultdict(collections.Counter)
    with ProcessPoolExecutor() as ex:
        for p, prog, t in ex.map(info, files, chunksize=16):
            progs[prog] += 1
            if prog[0] == 'GIANTS Editor 64bit' and (prog[1] or '').startswith('10.'):
                ge10.append(p)
                for (tag, ws), n in t.items(): tails[tag][ws] += n
    print('exporters:', progs.most_common(15))
    table = {tag for tag, c in tails.items() if c[' '] > c['']}
    print('GE10 files', len(ge10), 'space-before-slash tags:', sorted(table))
    print('mixed tags:', {t: dict(c) for t, c in tails.items() if len(c) > 1})
    ok = 0; bad = []
    with ProcessPoolExecutor() as ex:
        for p, err in ex.map(check, [(p, table) for p in ge10], chunksize=16):
            if err is None: ok += 1
            else: bad.append((os.path.relpath(p, sys.argv[1]), err))
    print('canonical identical:', ok, '/', len(ge10))
    for b in bad[:8]: print('  ', b[0]); print('     raw :', repr(b[1][1])); print('     ours:', repr(b[1][2]))
