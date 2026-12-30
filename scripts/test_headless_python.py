"""Exercise the actual CLI and stdio process, with isolated project and output files."""
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import zipfile
import zlib

from test_headless import EXE, DESC, cli

MAP = b"""<i3D name="Example" version="1.6">
<Files><File fileId="1" filename="dem.png"/></Files><Materials/><Shapes/>
<Scene>
<TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1"/>
<TransformGroup name="Farm" nodeId="99"/>
</Scene></i3D>"""

EDIT = """import betterGE as ge
assert ge.hasTerrain()
ge.setTerrainHeights(2, 2, [[12.0]])
ge.setName(ge.findByName('Farm'), 'Barn')
ge.createSpline([(0,0,0), (1,0,0), (2,0,0)], name='Lane', linear=True)
ge.createAnimationClip('Door', 1000)
ge.setKeyframe('Door', ge.findByName('Barn'), 0)
ge.setKeyframe('Door', ge.findByName('Barn'), 1000, rotation=(0, 90, 0))
"""
CHECK = """assert ge.findByName('Barn') is not None
assert len(ge.getSplinePoints(ge.findByName('Lane'))) == 3
assert abs(ge.getTerrainHeights(2, 2, 1, 1)[0][0]-12) < 0.01
assert len(ge.getKeyframes('Door',ge.findByName('Barn'))) == 2
print('OK')
"""


def dem():
    def chunk(name, data):
        return struct.pack('>I', len(data))+name+data+struct.pack('>I', zlib.crc32(name+data))
    header = struct.pack('>IIBBBBB', 5, 5, 16, 0, 0, 0, 0)
    return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR', header)+chunk(b'IDAT', zlib.compress(bytes(55)))+chunk(b'IEND', b'')


def stdio(root):
    args = [EXE, "--headless", "--mcp", "--root", root, "--write", "--python"]
    messages = []

    def req(tool, **params):
        i = len(messages)
        messages.append(json.dumps(dict(id=i, jsonrpc="2.0", method="tools/call",
                                        params=dict(name=tool, arguments=params))))
        return i

    def run(code, doc=1, **args):
        return req("run_python", document=doc, code=code, **args)

    ref = req("api_reference", search="getStableId")
    req("open_document", path="FS25_Map.zip")
    req("open_document", path="Farm")
    start = run("assert ge.getModData()['name']=='FS25_Map'\nn=ge.findByName('Farm')\nprint(ge.getName(n))")
    other = run("print('n' in globals())", 2)
    exception = run("ge.setName(n,'Wrong')\nraise ValueError('rollback')")
    timeout = run("ge.setName(n,'Late')\nwhile True: pass", timeout=1)
    write = run(f"open({str(root / 'unsafe.txt')!r},'w')")
    window = run("ge.Window('Test')")
    intact = run("print(ge.getName(n))")
    change = run(EDIT + "ge.setModValue('author','Test')\nprint(ge.getModData()['author'])")
    req("undo", document=1)
    undo = run("print(ge.getName(n),ge.getModData()['author'],ge.getTerrainHeights(2,2,1,1)[0][0])")
    req("redo", document=1)
    export = req("save_as", document=1, output="Out.zip")
    req("close_document", document=1)
    req("open_document", path="Out.zip")
    verify = run(CHECK+"assert ge.getModData()['author']=='Test'", 3)
    result = subprocess.run(args, input="\n".join(messages)+"\n", text=True, capture_output=True, timeout=40, encoding="utf-8")
    assert result.returncode == 0, (result.stderr, result.stdout)
    responses = [json.loads(s) for s in result.stdout.splitlines()]
    assert len(responses) == len(messages), responses
    values = {}
    for i, reply in enumerate(responses):
        assert i == reply["id"] and "result" in reply, reply
        text = reply["result"]["content"][0]["text"]
        error = i in (exception, timeout, write, window)
        assert bool(reply["result"].get("isError")) == error, (messages[i], text)
        values[i] = text if error else json.loads(text)
    assert "getStableId" in values[ref]["reference"]
    assert values[start]["output"] == values[intact]["output"] == "Farm"
    assert values[other]["output"] == "False"
    assert "rollback" in values[exception] and "Stopped after 1" in values[timeout]
    assert "PermissionError" in values[write] and not (root/"unsafe.txt").exists()
    assert "headless" in values[window], values[window]
    assert values[change]["output"].endswith("Test") and values[undo]["output"] == "Farm Mapper 0.0"
    assert len(values[export]["files"]) == 5 and values[verify]["output"] == "OK"
    with zipfile.ZipFile(root/"Out.zip") as z:
        assert z.testzip() is None and z.read("assets/unchanged") == b"unchanged"


def main():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        mod = root/"Farm"
        mod.mkdir()
        sources = {"modDesc.xml": DESC, "map/map.i3d": MAP, "map/dem.png": dem(), "assets/unchanged": b"unchanged"}
        with zipfile.ZipFile(root/"FS25_Map.zip", "w") as z:
            for name, data in sources.items():
                p = mod/name
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(data)
                z.writestr(name, data)
        script = root/"run.py"
        script.write_text("assert __name__ == '__main__' and __file__.endswith('run.py')\n"+EDIT, encoding="utf-8-sig")
        source, out = mod/"map/map.i3d", mod/"map/export.i3d"
        cli("run", script, "--input", source, "--output", out)
        script.write_text(CHECK)
        assert cli("run", script, "--input", out)["output"] == "OK"
        for name in ("export.i3d", "export.i3d.shapes", "export.i3d.anim", "export.i3d.1.png"):
            (mod/"map"/name).unlink()
        stdio(root)
        assert all((mod/name).read_bytes() == data for name, data in sources.items())
    print("Headless Python CLI, MCP, rollback, undo, terrain, Shapes and mod XML passed.")


if __name__ == "__main__":
    main()
