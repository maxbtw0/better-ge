"""Black-box GPU tests. Requires a wgpu adapter and the packaged Python runtime."""
import base64
import json
from pathlib import Path
import struct
import subprocess
import tempfile

from test_headless import EXE, cli
from test_headless_python import MAP, dem

SIZE = [401, 241]


def check_png(data):
    assert data.startswith(b"\x89PNG\r\n\x1a\n")
    assert list(struct.unpack(">II", data[16:24])) == SIZE


def readonly(root):
    args = [EXE, "--headless", "--mcp", "--root", root, "--render"]
    requests = [dict(id=0, jsonrpc="2.0", method="tools/list")]
    for name, params in [
        ("open_document", dict(path="map.i3d")),
        ("screenshot", dict(document=1, overview=True, size=SIZE)),
        ("edit_nodes", dict(document=1, edits=[dict(node=99, name="Other")])),
        ("close_document", dict(document=1)),
    ]:
        requests.append(dict(id=len(requests), jsonrpc="2.0", method="tools/call",
                             params=dict(name=name, arguments=params)))
    output = subprocess.run(args, input="".join(json.dumps(r)+"\n" for r in requests),
                            text=True, capture_output=True, check=True, timeout=60, encoding="utf-8")
    replies = [json.loads(s) for s in output.stdout.splitlines()]
    tools, opened, frame, closed = [replies[i]["result"] for i in (0, 1, 2, 4)]
    names = {t["name"] for t in tools["tools"]}
    assert {"get_camera", "set_camera", "screenshot", "pick_pixel", "visible_objects"} <= names
    assert not names.intersection({"edit_nodes", "save_as", "run_python"})
    assert not opened.get("isError") and not closed.get("isError")
    check_png(base64.b64decode(frame["content"][0]["data"], validate=True))
    assert replies[3]["error"]["code"] == -32602


def stdio(root):
    args = [EXE, "--headless", "--mcp", "--root", root, "--write", "--python"]
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8") as server:
        def call(name, error=False, **params):
            if name != "open_document":
                params.setdefault("document", 1)
            request = dict(id=1, jsonrpc="2.0", method="tools/call",
                           params=dict(name=name, arguments=params))
            print(json.dumps(request), file=server.stdin, flush=True)
            result = json.loads(server.stdout.readline())["result"]
            assert bool(result.get("isError")) == error, str(result)[:300]
            if error:
                return
            content = result["content"]
            info = json.loads(content[-1]["text"])
            if name == "screenshot":
                assert content[0]["mimeType"] == "image/png"
                png = base64.b64decode(content[0]["data"], validate=True)
                check_png(png)
                return png, info
            return info

        call("open_document", path="object.i3d")
        call("open_document", path="map.i3d")
        call("run_python", code="cube=ge.createObject('cube','Box',position=(0,0,0))")
        pose = call("set_camera", size=SIZE, camera=[0, 0, 4, 0, 0], lookAt=[0, 0, 0])
        call("set_camera", size=[50, 400], error=True)
        call("pick_pixel", pixel=SIZE, error=True)
        original, meta = call("screenshot", ids=True)
        assert meta["render"]["triangles"] > 0 and meta["labels"][0]["object"]["name"] == "Box", meta
        hit = call("pick_pixel", pixel=[200, 120])["hit"]
        assert hit["object"]["name"] == "Box" and hit["position"][2] > 0, hit
        call("run_python", code="ge.setTranslation(cube, 100, 0, 0)")
        moved, _ = call("screenshot", ids=True)
        assert moved != original and call("pick_pixel", pixel=[200, 120])["hit"] is None
        call("undo")
        assert call("pick_pixel", pixel=[200, 120])["hit"]["object"] == hit["object"]
        _, top = call("screenshot", document=2, overview=True, size=SIZE)
        assert top["orthoHeight"] > 0 and top["render"]["terrainChunks"] > 0, top
        assert call("pick_pixel", document=2, pixel=[200, 120])["hit"]["terrain"]
        assert not call("get_scene_summary", document=2)["unexported"]
        assert call("get_camera") == pose
        call("set_camera", node=hit["object"]["stableId"])
        assert call("pick_pixel", pixel=[200, 120])["hit"]["object"] == hit["object"]
        # A dense grid, one occluded shape, and a pair inside one locked group.
        call("open_document", path="grid.i3d")
        call("run_python", document=3, code="""pair=ge.findByName('Pair')
for k in range(81):
    name = 'Bridge'+str(k) if k < 2 else 'Box'+str(k)
    ge.createObject('cube', name, pair if k<2 else None, (2*(k%9-4),2*(k//9-4),0))
ge.createObject('cube','Hidden',position=(0,0,-4))""")
        image, stats = call("screenshot", document=3, camera=[0,0,20,0,0], orthoHeight=30,
                            size=SIZE, ids=True, labelLimit=3)
        assert stats["matchedObjects"] == 80 and len(stats["labels"]) == 3, stats
        page = call("visible_objects", document=3, grouped=False, limit=61)
        assert page["total"] == 81 and page["nextOffset"] == 61, page["total"]
        tail = call("visible_objects", document=3, grouped=False, offset=page["nextOffset"])
        items = page["items"] + tail["items"]
        assert len({x["object"]["stableId"] for x in items}) == 81
        assert all(x["object"]["name"] != "Hidden" for x in items)
        assert call("visible_objects", document=3, category="bridge")["total"] == 1
        bridges = call("visible_objects", document=3, category="bridge", grouped=False)["items"]
        assert len(bridges) == 2
        for item in bridges:
            hit = call("pick_pixel", document=3, pixel=item["pixel"])["hit"]
            assert hit["object"] == item["object"] and hit["group"]["name"] == "Pair", hit
        target = bridges[0]["object"]["stableId"]
        keys = [b["object"]["stableId"] for b in bridges]
        _, pair = call("screenshot", document=3, highlight=keys)
        first, second = pair["highlights"]
        assert first["rgb"] != second["rgb"] and first["pixels"] and second["pixels"]
        assert [x["object"]["stableId"] for x in pair["highlights"]] == keys
        call("screenshot", document=3, highlight=[target,target], error=True)
        plain, _ = call("screenshot", document=3)
        marked, stats = call("screenshot", document=3, highlight=target)
        assert plain != marked and stats["matchedObjects"] == 1
        _, stats = call("screenshot", document=3, detail=target)
        assert stats["matchedObjects"] == 1
        assert call("pick_pixel", document=3, pixel=[200,120])["hit"]["object"]["stableId"] == target
        server.stdin.close()
        assert server.wait(timeout=10) == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "dem.png").write_bytes(dem())
        (root / "map.i3d").write_bytes(MAP)
        (root / "object.i3d").write_text('<i3D version="1.6"><Files/><Materials/><Shapes/><Scene/></i3D>')
        (root / "grid.i3d").write_text('<i3D version="1.6"><Files/><Materials/><Shapes/><Scene>'
                                      '<TransformGroup name="Pair" nodeId="1" lockedgroup="true"/></Scene></i3D>')
        output = root / "top.png"
        cmd = ["render", root / "map.i3d", "--output", output, "--overview", "--size", "401x241"]
        cli(*cmd)
        check_png(output.read_bytes())
        cli(*cmd, error=True)
        readonly(root)
        stdio(root)
        assert (root / "map.i3d").read_bytes() == MAP
        assert (root / "dem.png").read_bytes() == dem()
    print("Headless rendering OK")
