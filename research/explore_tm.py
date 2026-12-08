import sys, pickle, struct
sys.path.insert(0, '.')
from i3dshapes import parse
sf = pickle.load(open(sys.argv[1], "rb"))
want = int(sys.argv[2]); flag = int(sys.argv[3])
for i, e in enumerate(sf.entities):
    if e.type != 1: continue
    s = parse.parse(e)
    for a in s["attachments"]:
        if a["flags"] == flag and len(a["data"]) == want:
            d = a["data"]
            print(s["name"], "nvert", len(s["pos"]), "corners", len(s["indices"]))
            print("pos uniq:", sorted({tuple(round(float(x),4) for x in p) for p in s["pos"]})[:10])
            for o in range(0, len(d), 4):
                u = struct.unpack_from('<I', d, o)[0]; f = struct.unpack_from('<f', d, o)[0]
                h = struct.unpack_from('<HH', d, o)
                print(f"{o:5d} {u:11d} {f:12.5g} {h}")
            sys.exit()
