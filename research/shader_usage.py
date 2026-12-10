# Shader-Nutzung im Basegame: pro Shader-XML Anzahl i3ds / Materialien / Materialien in mapUS.i3d + häufigste Varianten.
# Ausführen im Repo-Wurzelordner: python research/shader_usage.py
import os, re, sys, collections, xml.etree.ElementTree as ET
B = r"C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25"
sd = os.path.join(B, "data/shaders")
shaders = sorted(f for f in os.listdir(sd) if f.endswith(".xml"))
use_files = collections.Counter(); use_mats = collections.Counter(); variants = collections.defaultdict(collections.Counter)
mapus = collections.Counter()
fre = re.compile(rb'<File fileId="(\d+)" filename="([^"]*shaders/([A-Za-z0-9_]+\.xml))"')
mre = re.compile(rb'<Material [^>]*?customShaderId="(\d+)"[^>]*>')
vre = re.compile(rb'customShaderVariation="([^"]*)"')
def scan(path, counter_files=True):
    try: data = open(path, "rb").read()
    except Exception: return None
    ids = {m.group(1): m.group(3).decode() for m in fre.finditer(data)}
    if not ids: return collections.Counter()
    c = collections.Counter()
    for m in mre.finditer(data):
        s = ids.get(m.group(1))
        if s:
            c[s] += 1
            v = vre.search(m.group(0))
            variants[s][v.group(1).decode() if v else "(keine)"] += 1
    for s in set(ids.values()): use_files[s] += 1
    return c
for root, _, files in os.walk(B):
    for f in files:
        if f.endswith(".i3d"):
            c = scan(os.path.join(root, f))
            if c: use_mats.update(c)
mapus = scan("mapUS.i3d")
out = []
for s in shaders:
    x = open(os.path.join(sd, s), encoding="utf-8-sig").read()
    root = ET.fromstring(x)
    desc = root.get("description","") or ""
    typ = root.get("shaderType","") or ""
    nvar = len(root.findall(".//Variations/Variation"))
    npar = len(root.findall(".//Parameters/Parameter"))
    ntex = len(root.findall(".//Textures/Texture"))
    top = ", ".join(f"{k}×{v}" for k, v in variants[s].most_common(4))
    out.append(f"{s}\t{typ}\t{nvar}\t{npar}\t{ntex}\t{use_files[s]}\t{use_mats[s]}\t{mapus.get(s,0)}\t{top}\t{desc[:60]}")
print("\n".join(out))
