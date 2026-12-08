"""Derive GE formatting rules from the basegame corpus."""
import sys, os, collections, pickle
from concurrent.futures import ProcessPoolExecutor
sys.path.insert(0, os.path.dirname(__file__))
from i3dxml import doc as X

def stats(p):
    d = X.load(p)
    tail = collections.Counter(); text = collections.Counter(); orders = collections.defaultdict(set); attrsep = collections.Counter()
    prolog = ''.join(d.prolog)
    def walk(el, depth):
        tail[(el.tag, el.tail_ws, el.selfclose and not el.children)] += 1
        orders[el.tag].add(tuple(a[1] for a in el.attrs))
        for a in el.attrs: attrsep[(a[0], a[2], a[3])] += 1
        prev = None
        for i, c in enumerate(el.children):
            if isinstance(c, X.Text):
                nxt = el.children[i + 1] if i + 1 < len(el.children) else None
                ind_child = '\n' + '  ' * (depth + 1); ind_close = '\n' + '  ' * depth
                if nxt is None: kind = 'close_ok' if c.raw == ind_close else ('close_blank' if c.raw == '\n' + ind_close else 'close_other:' + repr(c.raw[:20]))
                else:
                    if c.raw == ind_child: kind = 'child_ok'
                    elif c.raw == '\n' + ind_child: kind = f'child_blank:{prev.tag if isinstance(prev, X.Element) else None}->{nxt.tag}'
                    else: kind = 'child_other:' + repr(c.raw[:20])
                text[(el.tag, kind)] += 1
            else:
                walk(c, depth + 1)
                prev = c
    walk(d.root, 0)
    return tail, text, orders, attrsep, prolog, ''.join(d.epilog)

if __name__ == '__main__':
    files = [os.path.join(r, f) for r, _, fs in os.walk(sys.argv[1]) for f in fs if f.endswith('.i3d')]
    T = collections.Counter(); TX = collections.Counter(); O = collections.defaultdict(collections.Counter); S = collections.Counter(); P = collections.Counter(); E = collections.Counter()
    with ProcessPoolExecutor() as ex:
        for tail, text, orders, sep, prolog, epi in ex.map(stats, files, chunksize=16):
            T.update(tail); TX.update(text); S.update(sep); P[prolog] += 1; E[epi] += 1
            for k, v in orders.items():
                for o in v: O[k][o] += 1
    pickle.dump((T, TX, O, S, P, E), open(sys.argv[2], 'wb'))
    print('prologs:', [(repr(k[:120]), v) for k, v in P.most_common(5)])
    print('epilogs:', E.most_common(3))
    print('attr separators:', S.most_common(5))
    print('tail/selfclose per tag (non-default):')
    bytag = collections.defaultdict(collections.Counter)
    for (tag, ws, sc), n in T.items(): bytag[tag][(ws, sc)] += n
    for tag, c in sorted(bytag.items()):
        print('   ', tag, dict(c))
    print('text kinds:')
    kinds = collections.Counter()
    for (tag, k), n in TX.items(): kinds[k if not k.startswith('child_blank') else 'child_blank'] += n
    print('   ', kinds.most_common(20))
    print('blank line transitions:', collections.Counter({(t, k): n for (t, k), n in TX.items() if 'blank' in k or 'other' in k}).most_common(40))
