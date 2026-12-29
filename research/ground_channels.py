"""Verify the LS25 terrainDetail layout and build the standalone bit inspector."""
import json
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import numpy as np

from terrain import gdm

ROOT = Path(__file__).resolve().parents[1]
LAYOUT = [(0, 4), (4, 3), (7, 3), (10, 1)]


def bounds(node):
    return int(node.get("firstChannel")), int(node.get("numChannels"))


def read_scene(path):
    scene = ET.parse(path)
    detail = scene.find(".//DetailLayer[@name='terrainDetail']")
    files = {f.get("fileId"): f.get("filename") for f in scene.iter("File")}
    assert detail.get("numDensityMapChannels") == detail.get("compressionChannels") == "11"
    assert [bounds(group) for group in detail.findall("Group")] == LAYOUT
    assert detail.get("combinedValuesChannels") == "0 4 0;4 3 0;7 3 0;10 1 0"
    assert detail.get("channelOverlayTypes") == "groundDetail;;spray"
    groups = [{int(o.get("value")): o.get("name") for o in group.findall("Option")}
              for group in detail.findall("Group")]
    overlays = [[o.get("name") for o in scene.iter("CombinedOverlayLayer") if o.get("type") == kind]
                for kind in ("groundDetail", "spray")]
    distances = [(r.get("match"), r.get("fileId"), files[r.get("fileId")].split("/")[-1])
                 for r in detail.findall("DistanceTexture")]
    return files[detail.get("densityMapId")], groups, overlays, distances


def inspect(data):
    reference = read_scene(ROOT / "mapUS.i3d")
    _, groups, overlays, distances = reference
    defaults = ET.parse(data / "maps/maps_fieldGround.xml").find("densityMaps")
    keys = ("groundTypes", "groundAngle", "sprayTypes", "water")
    for key, layout, options in zip(keys, LAYOUT, groups):
        cfg = defaults.find(key)
        assert cfg.get("useDefaultTerrainDetail") == "true" and bounds(cfg) == layout
        if key != "groundAngle":
            assert {int(o.get("value")) for o in cfg if "value" in o.attrib} == set(options)
    for key, layers in zip(("groundTypes", "sprayTypes"), overlays):
        for i, name in enumerate(layers, 1):
            tag = name.removesuffix("Chopper")
            assert int(defaults.find(f"{key}/{tag}").get("value")) == i
    assert [len(g) for g in groups] == [15, 7, 6, 1]
    assert [len(o) for o in overlays] == [15, 6]
    assert len(distances) == 26

    counts = {}
    for name in ("mapUS", "mapEU", "mapAS"):
        base = data / "maps" / name
        scene = read_scene(base / (name + ".i3d"))
        if name == "mapUS":
            assert scene == reference
        assert scene[1:3] == reference[1:3]
        path = (data / scene[0].removeprefix("$data/")).with_suffix(".gdm")
        raw = path.read_bytes()
        header, planes, _ = gdm.decode(raw)
        assert gdm.encode(header, planes) == raw, name + " byte roundtrip failed"
        assert [header[k] for k in ("dim", "chunk", "channels", "typeIndexChannels",
                                     "ranges", "bounds")] == [4096, 32, 11, 0, 1, []]
        hist = np.bincount(planes[0].ravel(), minlength=2048)
        assert len(hist) == 2048 and hist.sum() == 4096**2
        counts[name] = {int(v): int(hist[v]) for v in np.flatnonzero(hist)}
        print(name, "byte-identical", counts[name], flush=True)
    return dict(groups=groups, overlays=overlays, distances=distances, counts=counts)


if __name__ == "__main__":
    report = inspect(Path(sys.argv[1]))
    template = Path(__file__).with_suffix(".html").read_text(encoding="utf-8")
    payload = json.dumps(report, ensure_ascii=False).replace("<", r"\u003c")
    out = ROOT / "dist/Bodenkanaele-mapUS.html"
    out.parent.mkdir(exist_ok=True)
    out.write_text(template.replace("/*DATA*/null", payload), encoding="utf-8")
    print(out)
