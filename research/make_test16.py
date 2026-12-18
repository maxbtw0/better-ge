"""Generate T16 comparison fixtures from local T3, T15 and the installed FS25 lamps."""
from pathlib import Path
import re
import shutil

tests = Path(__file__).resolve().parents[1] / "tests"
dest = tests / "T16_licht"
profiles = Path("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/shared/ies")
template = tests / "T15_licht/05_IES.i3d"
source = tests / "T3_localTerrain_cultivatedSquare"


def generate():
    # Keep any GE edits and comparison images safe on reruns.
    dest.mkdir(exist_ok=False)
    (dest / "ge").mkdir()
    light = template.read_bytes()
    for i, profile in enumerate(["workLight", "frontLight", "backLight", "highBeam", "turnLight"], 1):
        name = f"{i:02}_{profile}"
        shutil.copyfile(profiles / (profile + ".ies"), dest / (name + ".ies"))
        shutil.copyfile(template.with_suffix(".i3d.shapes"), dest / (name + ".i3d.shapes"))
        xml = light.replace(b"05_IES", name.encode()).replace(b"oval.ies", (name + ".ies").encode())
        (dest / (name + ".i3d")).write_bytes(xml)

    # T3 already redirects terrain maps to local files. Keep the original untouched.
    shutil.copytree(source / "data", dest / "data", ignore=shutil.ignore_patterns("*.cache"))
    shutil.copyfile(source / "mapUS.i3d.shapes", dest / "mapUS.i3d.shapes")
    xml = (source / "mapUS.i3d").read_bytes()
    camera = rb'(<Camera name="persp" )translation="[^"]*" rotation="[^"]*"'
    view = rb'\g<1>translation="-259.7 58.2 -719.5" rotation="-17 24 0"'
    xml, count = re.subn(camera, view, xml)
    assert count == 1
    (dest / "mapUS.i3d").write_bytes(xml)


if __name__ == "__main__":
    generate()
