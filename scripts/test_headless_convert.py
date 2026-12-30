"""FS22 conversion through CLI, MCP and a named session. Needs FS25, FS22 and an FS22 mod with open decisions.

python scripts/test_headless_convert.py dist/betterGE.exe samples/modhub/FS22_limeStation.zip [FS22 map folder or ZIP]
With a map, the terrain choices are checked in previews as well, without writing the map.
"""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import uuid
import xml.etree.ElementTree as ET
import zipfile

from test_headless import EXE, cli

MOD = Path(sys.argv[2]).resolve()
MAP = Path(sys.argv[3]).resolve() if len(sys.argv) > 3 else None


def stdio(args, *calls):
    """Results of tools/list and the calls, errors as text."""
    reqs = [dict(id=0, jsonrpc="2.0", method="tools/list")]
    reqs += [dict(id=i, jsonrpc="2.0", method="tools/call", params=dict(name=n, arguments=a))
             for i, (n, a) in enumerate(calls, 1)]
    p = subprocess.run([EXE, "--headless", *args], input="".join(json.dumps(r)+"\n" for r in reqs),
                       capture_output=True, encoding="utf-8", timeout=120, check=True)
    tools, *rest = [json.loads(s) for s in p.stdout.splitlines()]
    out = []
    for reply in rest:
        if "error" in reply:
            out.append(reply["error"]["message"])
            continue
        r = reply["result"]
        text = r["content"][0]["text"]
        out.append(text if r.get("isError") else json.loads(text))
    return {t["name"] for t in tools["result"]["tools"]}, out


def version(data):
    return ET.fromstring(data).get("descVersion")


def command_line(root, mod):
    before = mod.read_bytes()
    preview = cli("convert", mod, "--dry-run")
    assert preview["preview"] and "output" not in preview and preview["fs22Found"], preview
    assert [p.name for p in root.iterdir()] == [mod.name], "a preview writes nothing"
    decision = preview["decisions"][0]
    other = next(i for i in range(len(decision["answers"])) if i != decision["answer"])

    choices = root/"choices.json"
    def choose(answers):
        choices.write_text(json.dumps({"answers": answers}), encoding="utf-8-sig")
        return ["--choices", choices]

    zipped = root/"FS25_Chosen.zip"
    for bad in [{"0": 0}, {decision["id"]: 99}]:
        cli("convert", mod, "--output", zipped, *choose(bad), error=True)
        assert not zipped.exists()
    result = cli("convert", mod, "--output", zipped, *choose({decision["id"]: other}))
    first = result["decisions"][0]
    assert first["id"] == decision["id"] and first["chosen"] and first["answer"] == other
    with zipfile.ZipFile(zipped) as z:
        assert z.testzip() is None and version(z.read("modDesc.xml")) == "100"
        assert len(z.namelist()) == result["files"]
    assert "Chosen – " in Path(result["report"]).read_text(encoding="utf-8")
    assert cli("info", zipped)["scenes"]
    cli("convert", mod, "--output", zipped, error=True)
    cli("convert", zipped, "--dry-run", error=True)
    cli("convert", mod, error=True)
    cli("convert", mod, "--dry-run", "--output", root/"FS25_Both", error=True)
    cli("convert", mod, "--output", root/"1 invalid", error=True)
    cli("info", mod, "--keep-scripts", error=True)

    folder = root/"FS25_Folder"
    result = cli("convert", mod, "--output", folder)
    assert version((folder/"modDesc.xml").read_bytes()) == "100"
    assert not any(d["chosen"] for d in result["decisions"])
    assert mod.read_bytes() == before
    assert not [p for p in root.iterdir() if p.name.startswith(".")], "temporary folders are gone"
    return decision["id"]


def servers(root, mod, key):
    request = dict(path=mod.name)
    names, (seen, denied, outside) = stdio(
        ["--mcp", "--root", root], ("inspect_conversion", request),
        ("convert_mod", dict(request, output="FS25_No")), ("inspect_conversion", dict(path="../x.zip")))
    assert "inspect_conversion" in names and "convert_mod" not in names
    assert seen["decisions"][0]["id"] == key and "Unknown tool" in denied and isinstance(outside, str)
    names, (done, escape) = stdio(
        ["--mcp", "--root", root, "--write"], ("convert_mod", dict(request, output="FS25_Mcp.zip", choices={"answers": {key: 0}})),
        ("convert_mod", dict(request, output="../FS25_Escape")))
    assert "convert_mod" in names and done["decisions"][0]["chosen"] and isinstance(escape, str)
    assert (root/"FS25_Mcp.zip").is_file() and not (root.parent/"FS25_Escape").exists()

    session = ["--session", "qa-" + uuid.uuid4().hex]
    cli(*session, "start", "--root", root, "--write")
    try:
        assert cli(*session, "convert", mod.name, "--dry-run")["preview"]
        assert cli(*session, "convert", mod.name, "--output", "FS25_Session.zip")["files"]
        assert (root/"FS25_Session.zip").is_file()
    finally:
        cli(*session, "stop", "--discard")


def terrain(root):
    def preview(maps=None, error=False):
        choices = root/"map.json"
        choices.write_text(json.dumps({"maps": maps or {}}))
        return cli("convert", MAP, "--dry-run", "--choices", choices, error=error)

    base = preview()["terrain"][0]
    scene, row, plant = base["scene"], base["textures"][0], base["plants"][0]
    target = next(t for t in base["textureTargets"] if t not in ("keep", row["target"]))
    region = "mapUS" if base["region"] != "mapUS" else "mapEU"
    new = preview({scene: {"region": region, "textures": {row["name"]: target}, "plants": {plant["name"]: "none"}}})["terrain"][0]
    assert new["region"] == region
    assert next(r for r in new["textures"] if r["name"] == row["name"])["target"] == target
    assert next(r for r in new["plants"] if r["name"] == plant["name"])["target"] == "none"
    preview({scene: {"textures": {row["name"]: "nonsense"}}}, error=True)
    preview({scene: {"plants": {"nonsense": "none"}}}, error=True)
    preview({"nonsense.i3d": {}}, error=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp).resolve()/"mods"
        folder.mkdir()
        source = Path(shutil.copy(MOD, folder))
        servers(folder, source, command_line(folder, source))
        if MAP:
            terrain(Path(tmp))
    print("FS22 conversion: preview, choices, ZIP, folder, path guards, MCP and session OK")
