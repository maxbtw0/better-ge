"""Parse every entity and report what is understood and what is left over."""
import sys, collections, pickle
from . import container, parse

sf = container.load(sys.argv[1])
if len(sys.argv) > 2:
    pickle.dump(sf, open(sys.argv[2], "wb"))
stats = collections.Counter()
tails = collections.defaultdict(list)
errs = collections.defaultdict(list)
opts = collections.Counter()
attflags = collections.Counter()
for i, e in enumerate(sf.entities):
    try:
        s = parse.parse(e)
    except Exception as ex:
        errs[e.type].append((i, repr(ex)))
        continue
    stats[(e.type, "ok")] += 1
    if s["tail"]:
        tails[e.type].append((i, s["name"], len(s["tail"]), s["tail"][:16].hex()))
    if s["kind"] == "shape":
        opts[(e.type, hex(s["opts"]))] += 1
        for a in s["attachments"]:
            attflags[(a["flags"], len(a["data"]))] += 0
            attflags[a["flags"]] += 1
print("parsed:", dict(stats))
for t, l in errs.items():
    print(f"ERR type {t}: {len(l)}", l[:3])
for t, l in tails.items():
    print(f"TAIL type {t}: {len(l)} entities with leftover bytes, e.g.:")
    for x in l[:5]: print("   ", x)
print("options:", sorted(opts.items(), key=lambda x: -x[1])[:40])
print("attachment flags:", {k: v for k, v in attflags.items() if v})
