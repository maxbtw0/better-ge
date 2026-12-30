"""Erzeugt tests/T23_debug/T23.i3d: Messfelder für die Debug-Ansichten des GIANTS Editors (Ansicht -> Debug).

Acht Zeilen mit je zwölf Feldern (oben nach unten), jedes Feld hat einen bekannten Wert:
1 Klarlack: Intensität 0,1/0,25/0,5/0,75/1 · Glätte 0/0,25/0,5/0,75/1 · Nässe 0,25/1 (vehicleShader)
2 Dreiecke: 1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64 Unterteilungen je Kante
3 Mip-Stufen: UV-Maßstab 2^-6 bis 2^5
4 Tiefe: Entfernung 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000 m (gleiche Bildgröße)
5 1 bis 12 durchsichtige Flächen hintereinander
6 1 bis 6 deckende Flächen · ohne Schattenwurf · ohne Schattenempfang · Vertexfarbe 0,25/0,5 · Vertex-Alpha 0,25/0,5
7 LOD-Stufe 0 bis 3 von vier (mehr zeichnet der GE nicht richtig), 0 und 1 von zwei, danach ohne LOD
8 0 bis 11 Punktlichter

Aufruf im Repo-Wurzelordner: python research/make_test23.py (braucht tests/T14_shader)
"""
import math, os, re, sys
import numpy as np
sys.path.insert(0, os.path.dirname(__file__))
from i3dshapes import container, write  # noqa: E402

# Normal-Flags: Normalen, vier UV-Sätze, Vertexfarbe, Tangenten
OPTS = 0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x20 | 0x80

OUT = "tests/T23_debug"
COLS, STEP, SIZE, EYE = 12, 0.85, 0.7, 6.8


def look(eye, target):
    """`persp` an `eye` mit Blick auf `target` (Blickrichtung = Ry(yaw) * Rx(pitch) * -Z)."""
    d = np.subtract(target, eye).astype(float)
    d /= np.linalg.norm(d)
    pitch, yaw = math.degrees(math.asin(d[1])), math.degrees(math.atan2(-d[0], -d[2]))
    return (f'<Camera name="persp" translation="{eye[0]:g} {eye[1]:g} {eye[2]:g}" rotation="{pitch:.4f} {yaw:.4f} 0" '
            f'visibility="false" nodeId="{{id}}" fov="60" nearClip="0.01" farClip="6000" orthographicHeight="10"/>')


def sun(yaw):
    return (f'<Light name="sun" translation="0 50 0" rotation="-47 {yaw:g} 0" nodeId="{{id}}" type="directional" color="1 1 1" '
            'emitDiffuse="true" emitSpecular="true" castShadowMap="true" depthMapBias="0.001" depthMapSlopeScaleBias="2" '
            'depthMapSlopeClamp="0.001" depthMapResolution="2048" shadowFarDistance="60" shadowExtrusionDistance="50" range="1000"/>')


def quad(shape_id, n=1, uv_scale=1.0, color=(1, 1, 1, 1)):
    """Quadrat (Kante SIZE) in der XY-Ebene mit Blick nach +Z, n x n Zellen."""
    y, x = [a.ravel() for a in np.meshgrid(np.arange(n + 1) / n, np.arange(n + 1) / n, indexing="ij")]
    nv, f = len(x), lambda a: np.asarray(a, dtype=np.float32)
    idx = []
    for i in range(n):
        for j in range(n):
            p, q = i * (n + 1) + j, (i + 1) * (n + 1) + j
            idx += [p, p + 1, q, p + 1, q + 1, q]
    uv = f(np.stack([x, y], 1) * uv_scale)
    const = lambda v: f(np.tile(v, (nv, 1)))
    return container.Entity(1, write.write({
        "kind": "shape", "etype": 1, "name": f"quad{shape_id}", "id": shape_id, "bv": (0.0, 0.0, 0.0, SIZE), "opts": OPTS,
        "vtxCompression": 0.0,
        "subsets": [{"firstVertex": 0, "numVertices": nv, "firstIndex": 0, "numIndices": len(idx), "uvDensity": [1.0] * 4}],
        "materialSlots": [""], "indices": np.array(idx), "pos": f(np.stack([(x - 0.5) * SIZE, (y - 0.5) * SIZE, 0 * x], 1)),
        "normals": const((0, 0, 1)), "tangents": const((1, 0, 0, 1)), "uv0": uv, "uv1": uv, "uv2": uv, "uv3": uv,
        "color": const(color), "attachments": [], "tail": b"",
    }))


def main():
    source = open("tests/T14_shader/a_kugeln/T14a.i3d", encoding="latin-1").read()
    vehicle = re.search(r'    <Material name="06_vehicleShader.*?</Material>', source, re.S)[0]
    files = re.search(r"  <Files>.*?</Files>", source, re.S)[0]
    texture = re.search(r'fileId="(\d+)" filename="[^"]*electricityBoxes_diffuse', files)[1]
    shapes, materials, nodes = [], [], []

    def shape(**kw):
        shapes.append(quad(len(shapes) + 1, **kw))
        return len(shapes)

    def material(body):
        materials.append(body.replace("{m}", str(len(materials) + 1)))
        return len(materials)

    def coat(intensity, smoothness, wet=0.0):
        x = re.sub(r'materialId="\d+"', 'materialId="{m}"', vehicle, count=1)
        x = re.sub(r' *<CustomParameter name="(clearCoat\w+|scratches_dirt_snow_wetness)"[^>]*/>\n', "", x)
        head, rest = x.split("\n", 1)
        return material(head + f'\n      <CustomParameter name="clearCoatIntensity" value="{intensity}"/>\n'
                        f'      <CustomParameter name="clearCoatSmoothness" value="{smoothness}"/>\n'
                        f'      <CustomParameter name="scratches_dirt_snow_wetness" value="0 0 0 {wet}"/>\n' + rest)

    def place(row, col, z=0.0, scale=1.0):
        return (col - (COLS - 1) / 2) * STEP * scale, (3.5 - row) * STEP * scale, z

    def node(name, at, s, m, scale=1.0, cast="true", receive="true"):
        return (f'<Shape name="{name}" translation="{at[0]:g} {at[1]:g} {at[2]:g}" scale="{scale:g} {scale:g} {scale:g}" shapeId="{s}" '
                f'nodeId="{{id}}" castsShadows="{cast}" receiveShadows="{receive}" materialIds="{m}"/>')

    grey = material('    <Material name="grey" materialId="{m}" diffuseColor="0.5 0.5 0.5 1" specularColor="0.2 1 0"/>')
    glass = material('    <Material name="glass" materialId="{m}" diffuseColor="0.5 0.5 0.5 0.2" specularColor="0.2 1 0" alphaBlending="true"/>')
    tex = material(f'    <Material name="tex" materialId="{{m}}" specularColor="0.2 1 0"><Texture fileId="{texture}"/></Material>')
    plain = shape()
    coats = [(i, 0.5) for i in (0.1, 0.25, 0.5, 0.75, 1)] + [(1, s) for s in (0, 0.25, 0.5, 0.75, 1)] + [(0, 0.5, 0.25), (0, 0.5, 1)]
    for c, values in enumerate(coats):
        nodes.append(node(f"1_{c}", place(0, c), plain, coat(*values)))
    for c, n in enumerate((1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64)):
        nodes.append(node(f"2_{c}", place(1, c), shape(n=n), grey))
    for c in range(COLS):
        nodes.append(node(f"3_{c}", place(2, c), shape(uv_scale=2.0 ** (c - 6)), tex))
    for c, d in enumerate((1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000)):
        s = d / EYE
        nodes.append(node(f"4_{c}", place(3, c, EYE - d, s), plain, grey, s))
    for c in range(COLS):
        nodes += [node(f"5_{c}_{k}", place(4, c, 0.01 * k), plain, glass) for k in range(c + 1)]
    for c in range(6):
        nodes += [node(f"6_{c}_{k}", place(5, c, 0.01 * k), plain, grey) for k in range(c + 1)]
    nodes.append(node("6_6", place(5, 6), plain, grey, cast="false"))
    nodes.append(node("6_7", place(5, 7), plain, grey, receive="false"))
    for c, col in enumerate(((0.25,) * 3 + (1,), (0.5,) * 3 + (1,), (1, 1, 1, 0.25), (1, 1, 1, 0.5))):
        nodes.append(node(f"6_{8 + c}", place(5, 8 + c), shape(color=col), grey))
    for c in range(COLS):
        if c < 6:
            # `level` ist bei 6,8 m aktiv: Grenzen davor unter 5 m, danach weit entfernt
            level, levels = (c, 4) if c < 4 else (c - 4, 2)
            limits = " ".join(["0"] + [str(k) for k in range(1, level + 1)] + [str(1000 + k) for k in range(level + 1, levels)])
            x, y, z = place(6, c)
            inner = "\n".join("      " + node(f"7_{c}_{k}", (0, 0, 0), plain, grey) for k in range(levels))
            nodes.append(f'<TransformGroup name="7_{c}" translation="{x:g} {y:g} {z:g}" lodDistance="{limits}" nodeId="{{id}}">\n{inner}\n    </TransformGroup>')
        else:
            nodes.append(node(f"7_{c}", place(6, c), plain, grey))
    for c in range(COLS):
        nodes.append(node(f"8_{c}", place(7, c), plain, grey))
        x, y, _ = place(7, c)
        for k in range(c):
            nodes.append(f'<Light name="8_{c}_{k}" translation="{x:g} {y:g} 0.1" nodeId="{{id}}" type="point" color="0.05 0.05 0.05" '
                         'emitDiffuse="true" emitSpecular="true" range="0.3"/>')
    nodes += [sun(-28), look((0, 0, EYE), (0, 0, 0))]
    count = [0]

    def number(_):
        count[0] += 1
        return str(count[0])
    body = re.sub(r"\{id\}", number, "\n".join("    " + n for n in nodes))
    os.makedirs(OUT, exist_ok=True)
    container.save(container.ShapesFile(10, 7, shapes), OUT + "/T23.i3d.shapes")
    # T23_splits.i3d: von Hand dieselbe Szene, Sonne mit shadowFarDistance=1000, numShadowMapSplits=5,
    # shadowMapSplitDistancesParameter=0.9 (wie mapUS) für die Ansicht Shadow Splits
    open(OUT + "/T23.i3d", "w", encoding="latin-1", newline="\n").write(f'''<?xml version="1.0" encoding="iso-8859-1"?>

<i3D name="T23" version="1.6" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://i3d.giants.ch/schema/i3d-1.6.xsd">
  <Asset>
    <Export program="GIANTS Editor 64bit" version="10.0.14"/>
  </Asset>

{files}

  <Materials>
{chr(10).join(materials)}
  </Materials>

  <Shapes externalShapesFile="T23.i3d.shapes">
  </Shapes>

  <Scene>
{body}
  </Scene>

</i3D>
''')
    print("T23:", len(shapes), "Shapes,", count[0], "Nodes")


if __name__ == "__main__":
    main()
