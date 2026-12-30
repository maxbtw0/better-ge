"""Black-box CLI and MCP tests. Run with python scripts/test_headless.py [path/to/betterGE.exe]."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile
import xml.etree.ElementTree as ET

EXE = Path(sys.argv[1] if len(sys.argv) > 1 else "dist/betterGE.exe").resolve()
SCENE = b"""<i3D name="x" version="1.6"><Files><File fileId="2" filename="test.dds"/></Files>
<Materials><Material name="Paint" materialId="4"/><Material name="Glass" materialId="5"/></Materials><Shapes externalShapesFile="model.i3d.shapes"/>
<Scene><TransformGroup name="House" translation="1 2 3" nodeId="1">
<Shape name="Roof" nodeId="2" shapeId="7" materialIds="4"/></TransformGroup></Scene></i3D>"""
DESC = b'<modDesc descVersion="96"><author>Mapper</author><version>1.0.0.0</version></modDesc>'
PATCH = [{"node": 1, "name": "Hall & gates", "translation": [10, 4, 20], "visible": False},
         {"createGroup": "Point", "parent": 1, "rotation": [0, 90, 0]}]


def cli(*args, error=False):
    p = subprocess.run([EXE, "--headless", *args], capture_output=True, timeout=30)
    assert p.returncode == (2 if error else 0), (p.returncode, p.stdout, p.stderr)
    return json.loads(p.stderr if error else p.stdout)


def verify(xml):
    n = ET.fromstring(xml).find("Scene/TransformGroup")
    assert n.get("translation") == "10 4 20" and n.get("visibility") == "false"
    assert n.get("name") == "Hall & gates" and n.find("TransformGroup").get("name") == "Point"


def mcp(root, write):
    with subprocess.Popen([EXE, "--headless", "--mcp", "--root", root] + (["--write"] if write else []),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as p:
        def request(method, **params):
            p.stdin.write(json.dumps(dict(jsonrpc="2.0", id=42, method=method, params=params)).encode() + b"\n")
            p.stdin.flush()
            reply = json.loads(p.stdout.readline())
            assert reply["id"] == 42
            return reply

        def call(tool, error=False, **args):
            r = request("tools/call", name=tool, arguments=args)["result"]
            assert bool(r.get("isError")) == error, r
            if not error:
                return json.loads(r["content"][0]["text"])

        try:
            hello = request("initialize", protocolVersion="2025-06-18")["result"]
            assert hello["serverInfo"]["name"] == "better-ge-headless"
            p.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
            assert request("ping")["result"] == {}
            names = {t["name"] for t in request("tools/list")["result"]["tools"]}
            assert ("edit_nodes" in names) == write and ("save_as" in names) == write
            assert "run_python" not in names
            assert call("list_documents")["write"] == write
            assert {"kind": "mod", "path": "Farm"} in call("list_projects")["items"]
            call("list_projects", path="..", error=True)
            call("open_document", path="../outside.i3d", error=True)
            call("open_document", path="Bad.zip", error=True)
            call("open_document", path="Farm", error=True)
            assert call("inspect_project", path="Farm")["mod"]["author"] == "Mapper"
            doc = call("open_document", path="Farm/modDesc.xml", scene="model.i3d")["document"]
            second = call("open_document", path="loose.i3d")["document"]
            assert len(call("list_documents")["documents"]) == 2
            tree = call("find_nodes", document=doc, limit=1)
            assert tree["nextOffset"] == 1 and tree["total"] == 2
            key = tree["items"][0]["stableId"]
            assert call("find_nodes", document=doc, name="ROO", parent=key)["total"] == 1
            call("get_node", document=second, node=key, error=True)
            assert call("get_node", document=doc, node=key)["translation"] == [1, 2, 3]
            assert call("list_resources", document=doc, kind="files")["items"][0]["filename"] == "test.dds"
            assert call("list_resources", document=doc, kind="materials")["items"][0]["name"] == "Paint"
            assert call("validate", document=doc)["total"] == 0
            if not write:
                assert request("tools/call", name="edit_nodes", arguments={})["error"]["code"] == -32602
                return
            call("edit_nodes", document=doc, edits=PATCH, dryRun=True)
            call("edit_nodes", document=doc, edits=PATCH+[{"node": 999, "visible": False}], error=True)
            assert call("get_node", document=doc, node=key)["name"] == "House"
            summary = call("get_scene_summary", document=doc)
            assert not summary["canUndo"] and summary["nodes"] == 2 and not summary["modified"]
            call("edit_nodes", document=doc, edits=[{**PATCH[0], "node": key}, PATCH[1]])
            assert call("get_node", document=doc, node=2)["worldPosition"] == [10, 4, 20]
            assert call("undo", document=doc)["summary"]["nodes"] == 2
            assert call("redo", document=doc)["summary"]["nodes"] == 3
            call("close_document", document=doc, error=True)
            call("save_as", document=doc, output="../bad.zip", error=True)
            call("save_as", document=doc, output="Edited.zip")
            call("save_as", document=doc, output="Edited.zip", error=True)
            call("close_document", document=doc)
            call("get_scene_summary", document=doc, error=True)
            doc = call("open_document", path="Edited.zip", scene="model.i3d")["document"]
            assert call("get_node", document=doc, node=1)["name"] == "Hall & gates"
            call("edit_nodes", document=doc, edits=[{"node": 1, "name": "Barn"},
                                                   {"node": 2, "material": {"slot": 0, "materialId": 5}}])
            call("save_as", document=doc, output="Barn.zip")
        finally:
            p.stdin.close()
            assert p.wait(timeout=10) == 0, p.stderr.read()


def main():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "Mod Test"
        mod = root / "Farm"
        mod.mkdir(parents=True)
        (mod / "modDesc.xml").write_bytes(DESC)
        (mod / "model.i3d").write_bytes(SCENE)
        (mod / "other.i3d").write_bytes(SCENE)
        (mod / "model.i3d.shapes").write_bytes(b"untouched")
        (root.parent / "outside.i3d").write_bytes(SCENE)
        with zipfile.ZipFile(root / "Bad.zip", "w") as z:
            z.writestr("../escape.i3d", SCENE)
            z.writestr("modDesc.xml", DESC)
        scene = root / "loose.i3d"
        scene.write_bytes(SCENE)
        patch = root / "patch.json"
        patch.write_text(json.dumps(PATCH), encoding="utf-8-sig")
        assert cli("info", scene)["nodes"] == 2
        assert cli("info", mod)["scenes"] == ["model.i3d", "other.i3d"]
        assert cli("find", scene, "--name", "House")["total"] == 1
        assert cli("edit", scene, "--patch", patch, "--dry-run")["count"] == 2
        cli("edit", scene, "--patch", patch, "--output", scene, error=True)
        out = root / "edited.i3d"
        cli("edit", scene, "--patch", patch, "--output", out)
        verify(out.read_bytes())
        assert cli("check", out)["total"] == 0
        broken = root / "broken.i3d"
        broken.write_bytes(SCENE.replace(b'materialIds="4"', b'materialIds="99"'))
        assert cli("check", broken)["total"] == 1
        broken.write_bytes(SCENE.replace(b'materialIds="4"', b'materialIds="4,4"'))
        assert cli("check", broken)["total"] == 0
        mcp(root, False)
        mcp(root, True)
        for name in ["Edited.zip", "Barn.zip"]:
            with zipfile.ZipFile(root / name) as z:
                assert z.testzip() is None
                assert z.read("model.i3d.shapes") == b"untouched"
                assert z.read("other.i3d") == SCENE and z.read("modDesc.xml") == DESC
                if name == "Edited.zip":
                    verify(z.read("model.i3d"))
                else:
                    assert b'name="Barn"' in z.read("model.i3d")
                    assert b'materialIds="5"' in z.read("model.i3d")
        assert not (root.parent / "bad.zip").exists()
        assert scene.read_bytes() == SCENE and (mod / "model.i3d").read_bytes() == SCENE
    print("Headless CLI, MCP, transactions, path guards and mod roundtrips passed.")


if __name__ == "__main__":
    main()
