"""Wie trifft ein `<clip rootNode filename>` einer Placeable-XML die Nodes des Gebäudes?

Prüft alle Clips des Basegames: Spur-Nodes der Animations-i3d, relativ zum Node der ersten Spur (hoch und Kind-Indizes
hinab), auf `rootNode` des Gebäudes übertragen. Ausgabe: Namen beider Seiten und Abstand der Ruhelagen am Clip-Anfang.
"""
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import numpy as np

from anim.anim import R, T, parse

DATA = Path("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data")


def scene(path):
    root = ET.parse(path).getroot()
    s = root.find("Scene")
    return s, {c: p for p in s.iter() for c in p}


def path_from(par, a, b):
    """(hoch, [Kind-Indizes]) von a nach b."""
    up = []
    n = a
    while n is not None:
        up.append(n)
        n = par.get(n)
    down, n = [], b
    while n not in up:
        down.append(list(par[n]).index(n))
        n = par[n]
    return up.index(n), down[::-1]


def follow(par, a, rel):
    for _ in range(rel[0]):
        a = par.get(a)
    for i in rel[1]:
        if a is None or i >= len(a):
            return None
        a = list(a)[i]
    return a


bad = 0
for f in sorted(DATA.rglob("*.xml")):
    text = f.read_text(encoding="utf-8", errors="replace")
    if "<clip " not in text or "rootNode" not in text:
        continue
    x = ET.fromstring(re.sub(r"^\ufeff", "", text).encode())
    if x.tag != "placeable":
        continue
    i3d = DATA / x.findtext("base/filename").replace("$data/", "").strip()
    s, par = scene(i3d)
    maps = {m.get("id"): m.get("node") for m in x.iter("i3dMapping")}
    for c in x.iter("clip"):
        def at(path):
            n = s
            for i in re.split(r"[>|]", path):
                if i:
                    n = list(n)[int(i)]
            return n
        target = at(maps[c.get("rootNode")])
        name = c.get("filename")
        a3d = DATA / name.replace("$data/", "") if name else i3d
        s2, par2 = scene(a3d)
        anim = parse(Path(str(a3d) + ".anim").read_bytes())
        ids = {n.get("nodeId"): n for n in s2.iter() if n.get("nodeId")}
        clip = next(k for st in anim.sets for k in st.clips if k.name.decode() == c.get("name"))
        first = ids[str(clip.tracks[0].node_id)]
        print(f.stem, c.get("rootNode"), "<-", first.get("name"), clip.name.decode())
        for t in clip.tracks:
            n = ids[str(t.node_id)]
            rel = path_from(par2, first, n)
            hit = follow(par, target, rel)
            if hit is None:
                bad += 1
                print("   FEHLT", n.get("name"), rel)
                continue
            d = np.abs(t.channel(T) - np.array([float(v) for v in hit.get("translation", "0 0 0").split()])).max(axis=1)
            print("   ", n.get("name"), rel, "->", hit.get("name"), "Translation:", round(float(d.min()), 4))
print("ohne Treffer:", bad)
