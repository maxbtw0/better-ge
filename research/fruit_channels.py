"""Build the standalone mapUS bit inspector from the local FS25 data directory."""
import json
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import numpy as np

from terrain import gdm

ROOT = Path(__file__).resolve().parents[1]


def inspect(data):
    scene = ET.parse(ROOT / "mapUS.i3d")
    files = {f.get("fileId"): f.get("filename") for f in scene.iter("File")}
    layer = scene.find(".//FoliageMultiLayer[@densityMapId='640']")
    assert [layer.get(k) for k in ("numChannels", "numTypeIndexChannels", "compressionChannels")] == ["11", "6", "6"]
    raw = (data / files["640"].removeprefix("$data/")).with_suffix(".gdm").read_bytes()
    header, planes, _ = gdm.decode(raw)
    assert gdm.encode(header, planes) == raw, "GDM byte roundtrip failed"
    assert (header["channels"], header["typeIndexChannels"], header["bounds"]) == (11, 6, [6])
    img = gdm.to_image(header, planes)
    counts = np.bincount(img.ravel(), minlength=2048)
    assert len(counts) == 2048 and counts.sum() == 4096**2

    # FruitTypeManager loads the base list in order, then appends new map types.
    order = {}
    for path in (data / "maps/maps_fruitTypes.xml", ROOT / "mapUS.xml"):
        for ref in ET.parse(path).findall("fruitTypes/fruitType"):
            xml = ET.parse(data / ref.get("filename").removeprefix("$data/"))
            name = xml.find("fruitType").get("name")
            order.setdefault(name, len(order) + 1)

    types = []
    for idx, ref in enumerate(layer.findall("FoliageType"), 1):
        fid, name = ref.get("foliageXmlId"), ref.get("name")
        xml = ET.parse(data / files[fid].removeprefix("$data/"))
        layers = xml.findall("foliageLayer")
        main = layers[0]
        assert (main.get("densityMapChannelOffset"), main.get("numDensityMapChannels")) == ("0", "4")
        fruit = xml.find("fruitType")
        assert (fruit is not None) == (name in order)
        if fruit is not None:
            assert fruit.get("name") == name
        haulm = xml.find("fruitType/haulm")
        assert len(layers) == 1 + int(haulm is not None)
        if haulm is not None:
            aux = layers[1]
            assert (aux.get("name"), aux.get("densityMapChannelOffset"), aux.get("numDensityMapChannels")) == ("haulm", "4", "1")
            assert len(aux.findall("foliageState")) == 1
            assert haulm.get("layerName") == name + "_haulm"
        states = [state.attrib.copy() for state in main.findall("foliageState")]
        assert 0 < len(states) <= 15
        by_name = {s["name"].upper(): j for j, s in enumerate(states, 1)}
        for transition in xml.findall("fruitType/harvest/transition"):
            src = by_name[transition.get("src").upper()]
            states[src - 1]["target"] = by_name[transition.get("target").upper()]
        types.append(dict(name=name, file=fid, path=files[fid], lua=order.get(name),
                          haulm=haulm.get("layerName") if haulm is not None else None,
                          chopper=xml.find("fruitType/harvest[@chopperUseHaulm='true']") is not None,
                          states=states, pixels=int(counts[idx::64].sum())))
    assert len(types) == 30
    print(f"{len(types)} types, {len(order)} fruits, {sum(len(t['states']) for t in types)} main states")
    print("Type 0 with state:", counts[64::64].sum(), "state 0 with type:", counts[1:64].sum())
    print("Bit 10:", counts[1024:].sum())
    for i, t in enumerate(types, 1):
        unexpected = sum(counts[i + 64 * j] for j in range(len(t["states"]) + 1, 16))
        flags = [[j for j, st in enumerate(t["states"], 1) if st.get(k) == "true"]
                 for k in ("isPreparable", "isHarvestReady", "isCut")]
        print(i, t["name"], t["lua"], len(t["states"]), *flags, t["pixels"], "outside:", unexpected)
    return dict(types=types, counts={int(v): int(counts[v]) for v in np.flatnonzero(counts)})


if __name__ == "__main__":
    report = inspect(Path(sys.argv[1]))
    template = Path(__file__).with_suffix(".html").read_text(encoding="utf-8")
    payload = json.dumps(report, ensure_ascii=False).replace("<", r"\u003c")
    out = ROOT / "dist/Fruchtkanaele-mapUS.html"
    out.parent.mkdir(exist_ok=True)
    out.write_text(template.replace("/*DATA*/null", payload), encoding="utf-8")
    print(out)
