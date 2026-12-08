"""Read-only sweep over every .i3d.shapes below a directory: container roundtrip + entity roundtrip + leftovers."""
import sys, os, collections, traceback
from concurrent.futures import ProcessPoolExecutor
sys.path.insert(0, os.path.dirname(__file__))
from i3dshapes import container, parse, write

def check(path):
    res = {"path": path, "types": collections.Counter(), "tails": collections.Counter(), "errors": [], "mismatch": [], "examples": []}
    try:
        raw = open(path, "rb").read()
        sf = container.load(path)
        res["version"] = sf.version
        res["container_ok"] = container.dumps(sf) == raw
        for i, e in enumerate(sf.entities):
            res["types"][e.type] += 1
            try:
                s = parse.parse(e, sf.version)
                if s["kind"] == "shape" and len(s["indices"]) and int(s["indices"].max()) >= len(s["pos"]):
                    res["errors"].append((i, e.type, "index out of range"))
                if s["kind"] == "navmesh" and s["numPolyVerts"] != sum(len(p[0]) for p in s["polys"]):
                    res["errors"].append((i, e.type, "numPolyVerts mismatch"))
                if s["tail"] and e.type not in (4, 5):
                    res["tails"][e.type] += 1
                    if len(res["examples"]) < 2: res["examples"].append((e.type, s["name"], len(s["tail"]), s["tail"][:24].hex()))
                if write.write(s) != e.data: res["mismatch"].append((i, e.type))
            except Exception as ex:
                res["errors"].append((i, e.type, repr(ex)[:120]))
    except Exception as ex:
        res["fatal"] = repr(ex)[:200]
    return res

if __name__ == "__main__":
    files = [os.path.join(r, f) for r, _, fs in os.walk(sys.argv[1]) for f in fs if f.endswith(".i3d.shapes")]
    agg = collections.defaultdict(collections.Counter); bad = collections.defaultdict(list)
    with ProcessPoolExecutor() as ex:
        for res in ex.map(check, files, chunksize=8):
            v = res.get("version", "?")
            if "fatal" in res: bad["fatal"].append((res["path"], res["fatal"])); continue
            agg[v]["files"] += 1
            agg[v]["container_ok"] += res["container_ok"]
            for t, n in res["types"].items(): agg[v][f"type{t}"] += n
            for t, n in res["tails"].items(): agg[v][f"tail_type{t}"] += n
            agg[v]["errors"] += len(res["errors"]); agg[v]["mismatch"] += len(res["mismatch"])
            rel = os.path.relpath(res["path"], sys.argv[1])
            if res["errors"]: bad[f"err_v{v}"].append((rel, res["errors"][:2]))
            if res["examples"]: bad[f"tail_v{v}"].append((rel, res["examples"]))
            if res["mismatch"]: bad[f"mismatch_v{v}"].append((rel, res["mismatch"][:3]))
    for v, c in agg.items(): print("VERSION", v, dict(c))
    for k, l in bad.items():
        print(f"--- {k}: {len(l)} files")
        for x in l[:6]: print("   ", x)
