"""Prüft `.i3d.anim`: Byte-Roundtrip und Semantik gegen die zugehörige i3d.

    py -3.12 anim_check.py [Ordner …]      (Standard: Basegame; liest nur)
"""
import collections
import re
import sys
from pathlib import Path

import numpy as np

from anim.anim import R, S, T, parse, write

GAME = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data"


def nodes_of(i3d: Path):
    text = i3d.read_text(encoding="latin1")
    scene = text[text.index("<Scene>"):text.index("</Scene>")]
    return {int(m[1]): dict(re.findall(r'(\w+)="([^"]*)"', m[0]))
            for m in re.finditer(r'<\w+ (?:"[^"]*"|[^">])*?\bnodeId="(\d+)"(?:"[^"]*"|[^">])*>', scene)}


def rest_error(track, attrs):
    """Je Kanal: kleinster Abstand irgendeines Keys zur Ruhelage der i3d (m, Grad, Faktor)."""
    out = {}
    for bit, name, default in ((T, "translation", "0 0 0"), (R, "rotation", "0 0 0"), (S, "scale", "1 1 1")):
        v = track.channel(bit)
        if v is None:
            continue
        rest = np.array([float(x) for x in attrs.get(name, default).split()])
        d = np.degrees(v.astype(float)) - rest if bit == R else v - rest
        if bit == R:
            d = (d + 180) % 360 - 180
        out[name] = np.abs(d).max(axis=1).min()
    return out


def main(dirs):
    files = [f for d in dirs for f in sorted(Path(d).rglob("*.anim"))]
    bad, masks, versions, missing = 0, collections.Counter(), collections.Counter(), 0
    for f in files:
        data = f.read_bytes()
        try:
            a = parse(data)
        except Exception as e:
            bad += 1
            print("FEHLER", f, e)
            continue
        same = write(a) == data
        bad += not same
        versions[a.version] += 1
        i3d = Path(str(f)[:-len(".anim")])
        nodes = nodes_of(i3d) if i3d.is_file() else {}
        print(("ok    " if same else "ANDERS"), f"v{a.version}", f)
        for s in a.sets:
            for c in s.clips:
                errors = collections.defaultdict(list)
                for t in c.tracks:
                    masks.update(t.mask.tolist())
                    assert (np.diff(t.time) > 0).all(), "Zeiten nicht streng steigend"
                    if t.node_id not in nodes:
                        missing += 1
                        continue
                    for k, v in rest_error(t, nodes[t.node_id]).items():
                        errors[k].append(v)
                assert len({t.node_id for t in c.tracks}) == len(c.tracks), "Node doppelt"
                near = {k: f"{sum(x < 0.02 for x in v)}/{len(v)}" for k, v in errors.items()}
                lo, hi = min(t.time[0] for t in c.tracks), max(t.time[-1] for t in c.tracks)
                print(f"         {s.name.decode()} / {c.name.decode()}: {c.duration:.0f} ms, Keys {lo:.0f}..{hi:.0f} ms, "
                      f"{len(c.tracks)} Spuren, Ruhelage getroffen {near}")
    print(f"\n{len(files)} Dateien, {bad} fehlerhaft, Versionen {dict(versions)}, "
          f"Masken { {hex(k): v for k, v in masks.items()} }, Spuren ohne Node {missing}")
    return bad


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:] or [GAME]) > 0)
