"""Schreibt nav.i3d + nav.i3d.shapes + nav.lua: Der GE erzeugt je Szene und Parametersatz ein Navmesh (siehe run_ge.py).

Aufruf: python research/navmesh/make_scene.py ZIELORDNER [szene,...] [parametersatz,...]
"""
import os
import sys
import numpy as np
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [os.path.dirname(HERE), HERE]
from i3dshapes import container, write  # noqa: E402
from cases import params, scenes  # noqa: E402

CPU_MESH = 0x01000000


def entity(sid, name, geo):
    pos = np.array(geo.v, "<f4")
    idx = np.array(geo.t).ravel()
    n = len(pos)
    c = pos.mean(0)
    return container.Entity(1, write.write({
        "kind": "shape", "etype": 1, "name": name, "id": sid, "bv": (*map(float, c), float(np.linalg.norm(pos - c, axis=1).max())),
        "opts": 0x1 | CPU_MESH, "vtxCompression": 0.0,
        "subsets": [{"firstVertex": 0, "numVertices": n, "firstIndex": 0, "numIndices": len(idx), "uvDensity": []}],
        "materialSlots": [""], "indices": idx, "pos": pos, "normals": np.tile(np.array([0, 1, 0], "<f4"), (n, 1)),
        "attachments": [], "tail": b"",
    }))


def main():
    out = sys.argv[1]
    sel = sys.argv[2].split(",") if len(sys.argv) > 2 and sys.argv[2] != "all" else None
    psel = sys.argv[3].split(",") if len(sys.argv) > 3 else None
    os.makedirs(out, exist_ok=True)
    sc = {k: v for k, v in scenes().items() if not sel or k in sel}
    pr = {k: v for k, v in params().items() if not psel or k in psel}
    container.save(container.ShapesFile(10, 7, [entity(i + 1, k, g) for i, (k, g) in enumerate(sc.items())]), out + "/nav.i3d.shapes")
    nodes = "\n".join(f'    <TransformGroup name="g_{k}" nodeId="{2 * i + 1}">\n      <Shape name="{k}" shapeId="{i + 1}" nodeId="{2 * i + 2}" '
                      f'castsShadows="true" receiveShadows="true" materialIds="1" buildNavMeshMask="0x1"/>\n    </TransformGroup>'
                      for i, k in enumerate(sc))
    open(out + "/nav.i3d", "w", newline="\n").write(f'''<?xml version="1.0" encoding="iso-8859-1"?>

<i3D name="nav" version="1.6" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://i3d.giants.ch/schema/i3d-1.6.xsd">
  <Asset>
    <Export program="GIANTS Editor 64bit" version="10.0.14"/>
  </Asset>

  <Materials>
    <Material name="grey" materialId="1" diffuseColor="0.5 0.5 0.5 1" specularColor="0.2 1 0"/>
  </Materials>

  <Shapes externalShapesFile="nav.i3d.shapes">
  </Shapes>

  <Scene>
{nodes}
  </Scene>

</i3D>
''')
    lua = ['local root = getRootNode()', 'local function run(scene, name, ...)', '  local id = createNavMesh(name)', '  link(root, id)',
           '  local ok = buildNavMesh(id, getChild(root, "g_" .. scene), ...)', '  print("NAV " .. name .. " " .. tostring(ok))', 'end']
    for s in sc:
        for p, v in pr.items():
            v = (*v[:5], float(np.radians(v[5])), *v[6:])  # Skriptfunktion: Radiant
            lua.append(f'run("{s}", "{s}__{p}", {", ".join(map(repr, v))}, 1, 0, "", 0)')
    lua.append('print("NAVDONE")')
    open(out + "/nav.lua", "w", newline="\n").write("\n".join(lua) + "\n")


if __name__ == "__main__":
    main()
