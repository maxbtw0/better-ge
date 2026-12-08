import sys, os, collections
c = collections.Counter(); v = collections.Counter(); n = 0
for root, _, files in os.walk(sys.argv[1]):
    for f in files:
        if f.endswith('.i3d.shapes'):
            h = open(os.path.join(root, f), 'rb').read(4); n += 1
            v[h[0]] += 1; c[h[2]] += 1
print("files", n, "versions", dict(v)); print("distinct seeds", len(c), "min", min(c), "max", max(c))
print(sorted(c.items())[:20])
