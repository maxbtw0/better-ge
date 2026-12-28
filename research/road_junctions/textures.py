"""Schreibt textures.js für die Kreuzungsdemo (Beläge aus dem Basegame, verkleinert als Data-URL) und packt alles in
dist/kreuzungsdemo.html. Beides bleibt lokal (gitignored), die Texturen gehören GIANTS.

Aufruf: py -3.12 research/road_junctions/textures.py
"""
import base64
import io
import json
from pathlib import Path

from PIL import Image

DATA = Path("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data")
INFRA = "textures/buildings/infrastructure"
SOURCES = {
    "usMain": (f"maps/mapUS/{INFRA}/mainRoad_diffuse.dds", (2048, 2048)),
    "euRoads": (f"maps/mapEU/{INFRA}/roads_diffuse.dds", (2048, 2048)),
    "euDirt": (f"maps/mapEU/{INFRA}/dirtRoad01_diffuse.dds", (2048, 512)),
    "usDirt": (f"maps/mapUS/{INFRA}/dirtRoad_diffuse.dds", (2048, 512)),
    "usGravel": (f"maps/mapUS/{INFRA}/gravelRoad_diffuse.dds", (2048, 512)),
    "asMain": (f"maps/mapAS/{INFRA}/mainRoad_diffuse.dds", (2048, 2048)),
    "damage": (f"maps/mapEU/{INFRA}/damageRoadDecal_diffuse.dds", (1024, 1024)),
    "cracks": (f"maps/mapAS/{INFRA}/roadDecals_diffuse.dds", (1024, 1024)),
    "grass": ("maps/mapEU/textures/terrain/grass01_diffuse.dds", (512, 512)),
    "noise": ("shared/blendingNoise.dds", None),
}

ALPHA = ("damage", "cracks")


def main():
    out = {}
    for name, (path, size) in SOURCES.items():
        image = Image.open(DATA / path).convert("RGBA" if name in ALPHA else "RGB")
        if size:
            image = image.resize(size, Image.LANCZOS)
        buffer = io.BytesIO()
        kind = "PNG" if name == "noise" or name in ALPHA else "JPEG"
        image.save(buffer, kind, **({} if kind == "PNG" else {"quality": 88}))
        out[name] = f"data:image/{kind.lower()};base64," + base64.b64encode(buffer.getvalue()).decode()
        print(name, image.size, len(buffer.getvalue()) // 1024, "KB")
    target = Path(__file__).with_name("textures.js")
    target.write_text("const TEXTURES = " + json.dumps(out) + ";\n", encoding="utf-8")
    here = target.parent
    page = (here / "index.html").read_text(encoding="utf-8")
    for script in ("textures.js", "core.js", "app.js"):
        page = page.replace(f'<script src="{script}"></script>', "<script>\n" + (here / script).read_text(encoding="utf-8") + "</script>")
    single = here.parents[1] / "dist" / "kreuzungsdemo.html"
    single.parent.mkdir(exist_ok=True)
    single.write_text(page, encoding="utf-8")
    print(single, len(page) // 1024, "KB")


if __name__ == "__main__":
    main()
