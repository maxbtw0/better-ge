"""Kleine Terrain-Testmap (64 m) mit Info-Layer fuer den Navmesh-Dialog des GE. Aufruf: python research/navmesh/make_terrain.py ORDNER"""
import os
import sys
import numpy as np
from PIL import Image
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [os.path.dirname(HERE), HERE]
from i3dshapes import container  # noqa: E402
from cases import Geo  # noqa: E402
from make_scene import entity  # noqa: E402

N = 65


def heights():
    """Sanfte Wellen, ein steiler Buckel und eine Kante; gerichtet, damit Achsen und Diagonale erkennbar sind."""
    z, x = np.mgrid[0:N, 0:N].astype(float)
    h = 20 + 1.5 * np.sin(x / 5) + 1.0 * np.cos(z / 7 + x / 11) + 6 * np.exp(-((x - 15) ** 2 + (z - 40) ** 2) / 18)
    h[(x > 45) & (z < 20)] += 3
    rng = np.random.default_rng(5)
    return h + rng.uniform(-0.15, 0.15, h.shape)


def grle(a):
    """Einkanal-GRLE wie research/terrain/grle.py."""
    out, f, i = bytearray(), a.ravel(), 0
    while i < len(f):
        j = i
        while j < len(f) and f[j] == f[i]:
            j += 1
        n = j - i
        if n == 1:
            out.append(int(f[i]))
        else:
            out += bytes([int(f[i])] * 2) + b"\xff" * ((n - 2) // 255) + bytes([(n - 2) % 255])
        i = j
    h, w = a.shape
    return (b"GRLE" + np.array([1, w // 256, 0, h // 256], "<u2").tobytes() + b"\0\x01\0\0\0" + np.uint32(len(out)).tobytes() + bytes(out))


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    raw = np.round(heights() / 255 * 65535).astype(np.uint16)
    Image.fromarray(raw).save(out + "/dem.png")
    w = np.full((N - 1, N - 1), 255, np.uint8)
    Image.fromarray(w).save(out + "/weight.png")
    for name, c in (("diffuse", (90, 120, 60)), ("normal", (128, 128, 255)), ("height", (128, 128, 128)), ("displacement", (128, 128, 128))):
        Image.new("RGB", (64, 64), c).save(f"{out}/{name}.png")
    info = np.zeros((256, 256), np.uint8)
    info[40:100, 150:230] = 1  # x 5.5..25.5, z -22..-7
    info[150:200, 60:90] = 2
    open(out + "/info.grle", "wb").write(grle(info))
    geo = Geo().box(-4, 15, -4, 0, 27, 2)
    container.save(container.ShapesFile(10, 7, [entity(1, "box", geo)]), out + "/nav.i3d.shapes")
    open(out + "/nav.i3d", "w", newline="\n").write('''<?xml version="1.0" encoding="iso-8859-1"?>

<i3D name="nav" version="1.6" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://i3d.giants.ch/schema/i3d-1.6.xsd">
  <Asset>
    <Export program="GIANTS Editor 64bit" version="10.0.14"/>
  </Asset>

  <Files>
    <File fileId="1" filename="dem.png"/>
    <File fileId="2" filename="weight.png"/>
    <File fileId="3" filename="diffuse.png"/>
    <File fileId="4" filename="normal.png"/>
    <File fileId="5" filename="height.png"/>
    <File fileId="6" filename="info.grle"/>
    <File fileId="8" filename="displacement.png"/>
    <File fileId="7" filename="$data/shaders/terrainShader.xml"/>
  </Files>

  <Materials>
    <Material name="grey" materialId="1" diffuseColor="0.5 0.5 0.5 1"/>
    <Material name="terrain" materialId="2" customShaderId="7"/>
  </Materials>

  <Shapes externalShapesFile="nav.i3d.shapes">
  </Shapes>

  <Scene>
    <TerrainTransformGroup name="terrain" static="true" collisionFilterGroup="0x100" collisionFilterMask="0xfffff9c3" nodeId="1" heightMapId="1" patchSize="65" maxLODDistance="750" heightScale="255" unitsPerPixel="1" lodBlendStart="200" lodBlendEnd="300" lodTextureSize="2048" materialId="2">
      <OccluderLods>
        <OccluderLod occLodLevel="0" occFaceCount="100" occMaxHausdorffDistance="7" occMaxHausdorffDistanceExtra="9" occMinHorizontalDistance="1" />
      </OccluderLods>
      <Layers>
        <LayerAttributes>
          <LayerAttribute name="color" type="float_linearRGB" />
          <LayerAttribute name="softness" type="float" minValue="0" maxValue="1" />
          <LayerAttribute name="materialId" type="enum" enumValues="field:0;dirt:1;grass:2;sand:3;sound:4;leaves:5;gravel:6;asphalt:7;" />
          <LayerAttribute name="aiDriveCost" type="float" minValue="-1" maxValue="100" />
        </LayerAttributes>
        <Layer name="grass01" detailMapId="3" normalMapId="4" heightMapId="5" displacementMapId="8" weightMapId="2" unitSize="2" displacementMaxHeight="0.25" attributes="0.155 0.082 0.037 0.5 2 8"/>
        <InfoLayer name="infoLayer" fileId="6" numChannels="2" runtime="true">
          <Group name="nav" firstChannel="0" numChannels="2">
            <Option value="1" name="a"/>
          </Group>
        </InfoLayer>
      </Layers>
    </TerrainTransformGroup>
    <Shape name="box" shapeId="1" nodeId="2" castsShadows="true" receiveShadows="true" materialIds="1" buildNavMeshMask="0x1"/>
  </Scene>

</i3D>
''')
    P = "0.3, 0.2, 2, 0.3, 0.9, math.rad(45), 25, 20, 12, 1.3"
    lua = ['local r = getRootNode()', 'local t = getChild(r, "terrain")', 'print("TERRAIN", t, getTerrainHeightAtWorldPos(t, 3.3, 0, 7.8))']
    for name, args in (("t1", '1, t, "", 0'), ("tcull", '1, t, "infoLayer", 1'), ("tcull2", '1, t, "infoLayer", 2'), ("tcull3", '1, t, "infoLayer", 3'), ("tmissing", '1, t, "gibtEsNicht", 1')):
        lua += [f'local id = createNavMesh("{name}")', 'link(r, id)', f'print("NAV", "{name}", buildNavMesh(id, r, {P}, {args}))']
    open(out + "/nav.lua", "w", newline="\n").write("\n".join(lua + ['delete(t)', 'print("NAVDONE")']) + "\n")


if __name__ == "__main__":
    main()
