"""Checks a converted FS22 map for the mistakes found in the first in-game test (Ellerbach).

    python research/check_converted_map.py <mod folder> [FS25 data folder]
"""
import os
import re
import sys

mod = sys.argv[1]
data = sys.argv[2] if len(sys.argv) > 2 else "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data"
bad = []


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read()


def attr(tag, name):
    m = re.search(rf'\b{name}="([^"]*)"', tag)
    return m and m[1]


def dds(path):
    """Format, size and mip count from the header."""
    path = os.path.splitext(path)[0] + ".dds"
    if not os.path.isfile(path):
        return None
    with open(path, "rb") as f:
        b = f.read(148)
    n = lambda o: int.from_bytes(b[o:o + 4], "little")
    code = b[84:88]
    return (n(128) if code == b"DX10" else code.decode("ascii", "replace"), n(16), n(12), n(28))


desc = read(os.path.join(mod, "modDesc.xml"))
for tag in re.findall(r"<map\s[^>]*>", desc):
    for name in ("defaultVehiclesXMLFilename", "defaultHandToolsXMLFilename", "defaultPlaceablesXMLFilename", "defaultItemsXMLFilename"):
        file = attr(tag, name)
        if not file:
            bad.append(f"modDesc: {name} missing")
        elif not file.startswith("$") and not os.path.isfile(os.path.join(mod, file)):
            bad.append(f"modDesc: {file} does not exist")
    config = read(os.path.join(mod, attr(tag, "configFilename")))
    scene = os.path.join(mod, re.search(r"<filename>\s*([^<]*?)\s*</filename>", config)[1])

text = read(scene)
base = os.path.dirname(scene)
files = dict(re.findall(r'<File fileId="(\d+)" filename="([^"]*)"', text))


def disk(name):
    return data + name[5:] if name.startswith("$data") else os.path.join(base, name)


# All textures of one kind share a texture array and must have one format.
for kind, reference in (("detailMapId", "grass01_diffuse"), ("normalMapId", "grass01_normal")):
    want = dds(f"{data}/maps/mapEU/textures/terrain/{reference}.dds")
    for tag in re.findall(r"<Layer [^>]*>", text):
        name = files.get(attr(tag, kind) or "", "")
        if dds(disk(name)) != want:
            bad.append(f"terrain {attr(tag, 'name')}: {name} is {dds(disk(name))}, the array needs {want}")

old_icons = {i for i, n in files.items() if "markerIcons_diffuse" in n}
for m in re.findall(r"<Material [^>]*/>|<Material [^>]*[^/]>.*?</Material>", text, re.S):
    name, shader = attr(m, "name"), files.get(attr(m, "customShaderId") or "", "")
    variation = attr(m, "customShaderVariation") or ""
    if any(f'fileId="{i}"' in m for i in old_icons):
        bad.append(f"material {name}: FS22 trigger symbol")
    if shader.endswith("vehicleShader.xml") and ("colorMask" in variation or variation.startswith("Decal") or "colorMat" in m or "RDT" in m):
        bad.append(f"material {name}: FS22 vehicle shader {variation}")
    if shader.endswith("oceanShader.xml"):
        if "Reflectionmap" in m or "$data/maps/textures/shared/water_normal" not in files.get(attr(re.search(r"<Normalmap[^>]*>", m)[0], "fileId"), ""):
            bad.append(f"material {name}: FS22 water")
        elif variation != "simple" and 'withSSRData="true"' not in m:
            bad.append(f"material {name}: water without SSR")

print("\n".join(bad) or "ok")
sys.exit(bool(bad))
