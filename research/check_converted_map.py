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
    """Format, size, mip count and what the engine really reads of it: mips only with their flag in the caps, the
    channels of BC7 only from the field that the texture tool of GIANTS writes (0xc: with alpha)."""
    path = os.path.splitext(path)[0] + ".dds"
    if not os.path.isfile(path):
        return None
    with open(path, "rb") as f:
        b = f.read(148)
    n = lambda o: int.from_bytes(b[o:o + 4], "little")
    code = b[84:88]
    return (n(128) if code == b"DX10" else code.decode("ascii", "replace"), n(16), n(12), n(28) if n(108) & 0x400000 else 1,
            hex(n(40)) if code == b"DX10" and n(128) == 98 else "-")


desc = read(os.path.join(mod, "modDesc.xml"))
for tag in re.findall(r"<map\s[^>]*>", desc):
    for name in ("defaultVehiclesXMLFilename", "defaultHandToolsXMLFilename", "defaultPlaceablesXMLFilename", "defaultItemsXMLFilename"):
        file = attr(tag, name)
        if not file:
            bad.append(f"modDesc: {name} missing")
        elif not file.startswith("$") and not os.path.isfile(os.path.join(mod, file)):
            bad.append(f"modDesc: {file} does not exist")
    if "scripts/missions/" in (attr(tag, "filename") or ""):
        bad.append("modDesc: mission script in the folder of FS22")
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

for tag in re.findall(r"<InfoLayer [^>]*>", text):
    if attr(tag, "runtime") != "true":
        bad.append(f"info layer {attr(tag, 'name')}: not kept at runtime, the game does not find it")
if "<helpers" in config:
    bad.append("map configuration: helpers of FS22")
for tag in re.findall(r"<type [^>]*>", desc):
    if "placeableTypes" in desc and "usbandry" in (attr(tag, "parent") or "") and not (attr(tag, "filename") or "").startswith("$dataS"):
        bad.append(f"building type {attr(tag, 'name')}: no script file, the game looks for it in the mod")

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

# Goods that lie on the ground: four textures each, in the formats of the base game.
def named(config, tag):
    m = re.search(rf'<{tag} filename="([^"]*)"', config)
    return read(os.path.join(mod, m[1])) if m and not m[1].startswith("$") else ""


fills = {n: s for n, s in re.findall(r'<fillType name="([^"]+)"(.*?)</fillType>', named(config, "fillTypes"), re.S)}
tipped = re.findall(r'<densityMapHeightType fillTypeName="([^"]+)"', named(config, "densityMapHeightTypes"))
for name in sorted({n for n in tipped if tipped.count(n) > 1}):
    bad.append(f"fill type {name}: listed twice as tippable")
for name in sorted(set(tipped) & set(fills)):
    tag = (re.search(r"<textures[^>]*>", fills[name], re.S) or [""])[0]
    for kind in ("diffuse", "normal", "height", "displacement", "distance"):
        file = (re.search(rf'\b{kind}\s*=\s*"([^"]*)"', tag) or [None, None])[1]
        want = dds(f"{data}/fillPlanes/" + ("distance/strawDistance_diffuse" if kind == "distance" else f"straw_{kind}") + ".dds")
        if not file:
            bad.append(f"fill type {name}: no {kind} texture")
        else:
            have = dds(data + file[5:] if file.startswith("$data") else os.path.join(mod, file))
            if have != want:
                bad.append(f"fill type {name}: {kind} {file} is {have}, the array needs {want}")

# Without the occluder cache the game computes for minutes; the pause looks like a hang.
# Only scenes the maps really load, mods keep old files around.
i3ds, todo = set(), [os.path.normpath(os.path.join(mod, m)) for m in re.findall(r'<filename>([^<$]*\.i3d)', config)]
while todo:
    path = todo.pop()
    if path in i3ds or not os.path.isfile(path):
        continue
    i3ds.add(path)
    for name in re.findall(r'(?:filename|shapeSource|xmlFilename)="([^"$]*\.(?:i3d|xml))"', read(path)):
        todo += [os.path.normpath(os.path.join(base, name)) for base in (os.path.dirname(path), mod)]
i3ds = sorted(p for p in i3ds if p.endswith(".i3d"))
if not i3ds:
    bad.append("no scene found in the map configuration")
for path in i3ds:
    text, rel = read(path), os.path.relpath(path, mod)
    if "<TerrainTransformGroup" in text and re.search(r"<OccluderLods>", text):
        cache = path + ".terrain.occluders.cache"
        lods = re.search(r'occNumLODs="(\d+)"', text)[1]
        if not os.path.isfile(cache):
            bad.append(f"{rel}: no terrain occluder cache")
        elif open(cache, "rb").read(12)[8:12] != int(lods).to_bytes(4, "little"):
            bad.append(f"{rel}: occluder cache does not fit occNumLODs={lods}")
    shader = {m[1] for m in re.finditer(r'<File fileId="(\d+)" filename="[^"]*fruitGrowthFoliageShader.xml"', text)}
    n = sum(1 for m in re.finditer(r"<Material ([^>]*)>(.*?)</Material>", text, re.S)
            if "SEASONAL" in m[1] and "mMaskMap" not in m[2] and re.search(r'customShaderId="(\d+)"', m[1])[1] in shader)
    if n:
        bad.append(f"{rel}: {n} seasonal plant materials without mMaskMap")
    if re.search(r'<Attribute [^>]*value="[^"]*\\[^"]*\.xml"', text):
        bad.append(f"{rel}: backslash in a path")

# Messages of the second in-game test.
from pathlib import Path

placed = attr(re.search(r"<map\s[^>]*>", desc)[0], "defaultPlaceablesXMLFilename")
placed = re.sub(r"<!--.*?-->", "", read(os.path.join(mod, placed)), flags=re.S) if placed and not placed.startswith("$") else ""
if "mapBoundId" in placed:
    bad.append(f"start list: {placed.count('mapBoundId')} times mapBoundId")
ids = re.findall(r'uniqueId="([^"]*)"', placed)
if len(ids) != len(set(ids)):
    bad.append("start list: uniqueId used twice")
for m in re.finditer(r'<placeable ([^>]*?)(/>|>(.*?)</placeable>)', placed, re.S):
    name = attr(m[1], "filename") or ""
    file = Path(mod, name.replace("$mapdir$/", ""))
    if not name.startswith("$mapdir$/") or not file.is_file():
        continue
    x = re.sub(r"<!--.*?-->", "", read(file), flags=re.S)
    if "<section " in x and "<husbandryFence>" not in (m[3] or ""):
        bad.append(f"start list: {name} without its fence")
    if "<husbandry" in x and "<food" in x and "<unloadTrigger" not in x[x.index("<food"):]:
        bad.append(f"{name}: food without unload trigger")
    if 'type="pdlc_' in x:
        bad.append(f"{name}: type of a DLC")
    if re.search(r'<display [^>]*olor="[^" ]+ [^" ]+ [^" ]+ [^" ]+"', x):
        bad.append(f"{name}: color with four values")
bare = {n for n, x in re.findall(r'<fillType name="(\w+)"(.*?)</fillType>', read(data + "/maps/maps_fillTypes.xml"), re.S) if "<pallet " not in x}
for file in Path(mod).rglob("*.xml"):
    shop = re.search(r"<palletBuyingStation .*?</palletBuyingStation>", read(file), re.S)
    if shop and bare & set(re.findall(r'<fillType name="(\w+)"', shop[0])):
        bad.append(f"{file.relative_to(mod)}: pallet shop sells goods without pallets, the game stops with a Lua error")
for file in Path(mod).rglob("*.xml"):
    if not re.search(r"<(placeable|vehicle)\b", read(file)) or "foliage" in file.parts:
        continue
    for name in sorted(set(re.findall(r'="\$data/([^"]*\.(?:i3d|xml|wav|ogg))"', re.sub(r"<!--.*?-->", "", read(file), flags=re.S)))):
        p = Path(data, name)
        if not p.is_file() and not p.with_suffix(".ogg").is_file():
            bad.append(f"{file.relative_to(mod)}: $data/{name} is missing in FS25")

# A picture of the wrong kind crashed the game while loading (Landersum): arrays only fit shaders that expect them.
variations = {}
for file in Path(mod).rglob("*.i3d"):
    x = read(file)
    names = dict(re.findall(r'<File fileId="(\d+)" filename="([^"]*)"', x))
    for m in re.findall(r"<Material [^>]*/>|<Material [^>]*[^/]>.*?</Material>", x, re.S):
        shader = names.get(attr(m, "customShaderId"), "")
        where = f"{file.relative_to(mod)}: material {attr(m, 'name')}"
        if shader.startswith("$data/"):
            if shader not in variations:
                code = read(data + shader[5:]) if os.path.isfile(data + shader[5:]) else ""
                variations[shader] = set(re.findall(r'<Variation\s+name\s*=\s*"([^"]*)"', code))
            v = attr(m, "customShaderVariation")
            if v and v not in variations[shader]:
                bad.append(f"{where}: {os.path.basename(shader)} of FS25 has no variation {v}")
        for tag, i in re.findall(r'<(Texture|Normalmap|Glossmap) [^>]*?fileId="(\d+)"', m):
            name = names.get(i, "")
            p = os.path.splitext(data + name[5:] if name.startswith("$data") else os.path.join(file.parent, name))[0] + ".dds"
            if shader.endswith(("groundHeightShader.xml", "fillPlaneShader.xml")) or not os.path.isfile(p):
                continue
            with open(p, "rb") as f:
                h = f.read(148)
            if h[84:88] == b"DX10" and int.from_bytes(h[140:144], "little") > 1:
                bad.append(f"{where}: {tag} is a texture array")
for tag in re.findall(r"<(?:deco|paintable)Foliage [^>]*>", config):
    if (attr(tag, "numStateChannels") or "4") != "4" and attr(tag, "numChannels") != attr(tag, "numStateChannels"):
        bad.append(f"{attr(tag, 'layerName')}: the game takes four channels without numChannels")

print("\n".join(bad) or "ok")
sys.exit(bool(bad))
