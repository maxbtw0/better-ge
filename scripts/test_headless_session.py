"""Black box test for a named, loopback-only session shared between CLI and MCP."""
import base64
import json
from pathlib import Path
import subprocess
import tempfile
import uuid

from test_headless import EXE, cli
from test_headless_render import check_png

NAME = "qa-" + uuid.uuid4().hex


def client(*args, error=False):
    return cli("--session", NAME, *args, error=error)


def call(method, **params):
    return client("call", method, json.dumps(params))


def stdio():
    reqs = [
        dict(id=0, jsonrpc="2.0", method="tools/list"),
        dict(id=1, jsonrpc="2.0", method="tools/call",
             params=dict(name="list_documents", arguments={})),
        dict(id=2, jsonrpc="2.0", method="tools/call",
             params=dict(name="render_views", arguments=dict(document=1, node=2, views=3, size=[401, 241]))),
    ]
    reply = subprocess.run([EXE, "--headless", "--session", NAME, "--mcp"], capture_output=True,
                           input="".join(json.dumps(r)+"\n" for r in reqs), timeout=60, encoding="utf-8", check=True)
    tools, docs, views = [json.loads(s)["result"] for s in reply.stdout.splitlines()]
    names = {t["name"] for t in tools["tools"]}
    assert {"nearby", "relationships", "set_region", "render_views"} <= names
    assert len(json.loads(docs["content"][0]["text"])["documents"]) == 1
    assert len(views["content"]) == 4, str(views)[:160]
    for image in views["content"][:-1]:
        check_png(base64.b64decode(image["data"]))


def exercise(root):
    client("open", "farm.i3d")
    call("run_python", code="""barn = ge.createObject('cube','Barn',ge.findByName('Yard'),(0,0,0))
gate = ge.createObject('cube','Gate',ge.findByName('Yard'),(3,0,0))
far = ge.createObject('cube','House',position=(50,0,0))""")
    nodes = client("find", "--name", "Barn")["items"]
    node = nodes[0]["nodeId"]
    assert client("nearby", "--center", "0,0,0", "--radius", "6", "--ungrouped")["total"] == 2
    assert client("nearby", "--node", str(node), "--radius", "6", "--category", "gate", "--ungrouped")["total"] == 1
    rel = client("relationships", "--node", str(node), "--ungrouped")
    assert rel["items"][0]["relation"] == "sameLockedGroup", rel
    assert rel["items"][0]["distance"] == 3
    assert rel["group"]["name"] == "Yard"
    stdio()
    assert client("status")["documents"][0]["unexported"]
    client("stop", error=True)
    def render(stem, *params):
        return client("render", "--output", root/(stem+".png"), *params)

    auto = render("auto", "--node", str(node), "--auto-view", "--size", "401x241")
    assert len(auto["candidatePixels"]) == 8 and max(auto["candidatePixels"]) > 0
    base = render("before", "--camera", "0,0,5,0,0", "--baseline")
    assert base["baseline"] and base["assetsReused"]
    assert render("repeat")["cached"]
    assert render("same", "--compare")["changedPixels"] == 0
    assert render("objects", "--object-map")["visibleNodes"] >= 1
    assert "field" in render("classes", "--semantic-map")["legend"]
    assert render("depth", "--depth", "--depth-range", "10")["depthRange"] == 10
    for name in ["auto", "before", "repeat", "depth", "objects", "classes"]:
        check_png((root/(name+".png")).read_bytes())
    call("run_python", code="ge.setTranslation(barn, 10, 0, 0)")
    diff = render("diff", "--compare")
    assert diff["changedPixels"] > 0 and diff["assetsReused"], diff
    client("undo")
    assert render("restored", "--compare")["changedPixels"] == 0
    batch = render("set", "--node", str(node), "--views", "4")
    assert len({tuple(v["camera"]) for v in batch["views"]}) == 4
    for i in range(1, 5):
        check_png((root/f"set-{i:02}.png").read_bytes())
    client("render", "--output", root/"set.png", "--views", "4", "--node", str(node), error=True)
    client("region", "--region", "0,0,6")
    region = render("region", "--size", "401x241", "--camera", "25,0,70,0,0", "--object-map")
    assert region["region"] == [0,0,6] and region["visibleNodes"] == 2, region
    full = render("full", "--region", "all", "--size", "401x241", "--camera", "25,0,70,0,0", "--object-map")
    assert full["visibleNodes"] == 3, full
    client("close", "--discard")
    assert not client("status")["documents"]


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        f = folder/"farm.i3d"
        text = ('<i3D version="1.6"><Files/><Materials/><Shapes/><Scene>'
                '<TransformGroup nodeId="2" name="Yard" lockedgroup="true"/></Scene></i3D>')
        f.write_text(text)
        client("start", "--root", folder, "--write", "--python")
        try:
            client("start", "--root", folder, error=True)
            exercise(folder)
        finally:
            client("stop", "--discard")
        assert f.read_text() == text
        client("status", error=True)
    print("Persistent CLI, MCP, cache, comparison, orbit, diagnostics, region and spatial queries OK")
