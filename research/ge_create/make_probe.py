"""Mini-Map mit Terrain, Spline-OberflÃ¤chen und HÃ¶henmanipulatoren fÃ¼r die GE-Messung (Lua: probe.lua)."""
import zlib, struct, os, random
out = os.path.join(os.path.dirname(__file__), '..', '..', 'tests', 'T27_probe')
def png(name, w, h, px, bits=16, ct=0):
    c = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d))
    raw = b''.join(b'\0' + b''.join(px(x, y) for x in range(w)) for y in range(h))
    open(os.path.join(out, name), 'wb').write(b'\x89PNG\r\n\x1a\n' + c(b'IHDR', struct.pack('>IIBBBBB', w, h, bits, ct, 0, 0, 0)) + c(b'IDAT', zlib.compress(raw)) + c(b'IEND', b''))
u16 = lambda v: struct.pack('>H', int(v))
png('dem.png', 257, 257, lambda x, y: u16(round(40 / 255 * 65535)))
png('weight.png', 256, 256, lambda x, y: b'\xff', 8)
png('diffuse.png', 64, 64, lambda x, y: b'\x70\x80\x60', 8, 2)
png('normal.png', 64, 64, lambda x, y: b'\x80\x80\xff', 8, 2)
png('grey.png', 64, 64, lambda x, y: b'\x40', 8)
rnd = random.Random(5)
H = [[rnd.randrange(65536) for _ in range(9)] for _ in range(9)]
png('stamp9.png', 9, 9, lambda x, y: u16(H[y][x]))
png('stamp33.png', 33, 33, lambda x, y: u16(x * 1500 + y * 400))
png('flat33.png', 33, 33, lambda x, y: u16(65535))
json = {'stamp9': H}
S1 = [(x * 12 + rnd.uniform(-3, 3), rnd.uniform(0, 12), z * 14 + rnd.uniform(-3, 3)) for z in range(3) for x in range(4)]
S1 = [tuple(round(c, 3) for c in p) for p in S1]
def surf(name, i, nu, nv, pts):
    return f'    <NurbSurface name="{name}" shapeId="{i}" numU="{nu}" numV="{nv}">\n' + ''.join(f'      <cv p="{p[0]:g} {p[1]:g} {p[2]:g}"/>\n' for p in pts) + '    </NurbSurface>\n'
def man(name, nid, fid, t, s=(1, 1, 1), ry=0, **k):
    a = dict(type=0, mode=2, noiseSeed=1, noiseFrequency=0.25, noisePersistence=0.6, noiseOctave=8, falloff=0, falloffEdge=0); a.update(k)
    return f'    <PPHeightManipulator name="{name}" translation="{t[0]} {t[1]} {t[2]}" rotation="0 {ry} 0" scale="{s[0]} {s[1]} {s[2]}" nodeId="{nid}" fileId="{fid}" ' + ' '.join(f'{x}="{y}"' for x, y in a.items()) + '/>\n'
def shape(name, nid, sid, t):
    return f'    <Shape name="{name}" translation="{t[0]} {t[1]} {t[2]}" shapeId="{sid}" nodeId="{nid}" castsShadows="false" receiveShadows="false" distanceBlending="false" materialIds="2"/>\n'
# unprocessed.png = Kopie der Heightmap aus T13
files = ['dem.png', 'weight.png', 'diffuse.png', 'normal.png', 'grey.png', 'stamp9.png', 'stamp33.png', 'flat33.png', 'unprocessed.png']
nodes = (shape('S1', 20, 1, (-20.25, 45, -20.5))
  + man('M_9', 30, 6, (10, 45, 10)) + man('M_33', 31, 7, (10, 45, 10)) + man('M_33s', 32, 7, (10, 45, 10), (0.5, 0.25, 0.75))
  + man('M_33r', 33, 7, (10, 45, 10), (1, 0.2, 1), 30) + man('M_min', 34, 7, (10, 30, 10), (1, 0.5, 1), mode=0) + man('M_max', 35, 7, (10, 30, 10), (1, 0.5, 1), mode=1)
  + man('M_fall', 36, 8, (10, 45, 10), (1, 0.2, 1), falloff=6) + man('M_fallE', 37, 8, (10, 45, 10), (1, 0.2, 1), falloff=6, falloffEdge=0.5)
  + man('M_noise', 38, 8, (10, 45, 10), (1, 0.2, 1), type=1) + man('M_smooth', 39, 7, (10, 45, 10), type=2))
xml = f'''<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="T27_probe" version="1.6" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://i3d.giants.ch/schema/i3d-1.6.xsd">
  <Asset><Export program="Better GE" version="1"/></Asset>
  <Files>
{''.join(f'    <File fileId="{i+1}" filename="{f}"/>{chr(10)}' for i, f in enumerate(files))}  </Files>
  <Materials><Material name="terrain_mat" materialId="1"/><Material name="surface_mat" materialId="2" diffuseColor="1 1 1 1"/></Materials>
  <Shapes>
{surf('S1geo', 1, 4, 3, S1)}  </Shapes>
  <Scene>
    <TerrainTransformGroup name="terrain" static="true" collisionFilterGroup="0x100" collisionFilterMask="0xfffff9c3" nodeId="10" heightMapId="1" patchSize="65" maxLODDistance="750" heightScale="255" unitsPerPixel="1" lodBlendStart="200" lodBlendEnd="300" lodTextureSize="256" lodBlendStartDynamic="50" lodBlendEndDynamic="65" materialId="1">
      <Layers>
        <Layer name="grass01" detailMapId="3" normalMapId="4" heightMapId="5" unitSize="2" weightMapId="2"/>
      </Layers>
    </TerrainTransformGroup>
{nodes}  </Scene>
</i3D>
'''
open(os.path.join(out, 'T27_probe.i3d'), 'w', newline='\n').write(xml)

# Jedes Objekt auf ein eigenes 100-m-Feld (Ursprung = Feldecke + 30 m)
cells = {}
def place(m):
    k = len(cells); cx, cz = -400 + (k % 4) * 100, -400 + (k // 4) * 100
    cells[m[1]] = (cx, cz)
    x, y, z = m[2].split()
    return f'name="{m[1]}" translation="{cx + 30.25 if m[1][0] == "S" else cx + 30} {y} {cz + 29.5 if m[1][0] == "S" else cz + 30}"'
import re
nodes = nodes.replace(shape('S1', 20, 1, (-20.25, 45, -20.5)), shape('S1_f5', 20, 1, (0, 45, 0)) + shape('S1_f0', 21, 1, (0, 45, 0)) + shape('S1_f1', 22, 1, (0, 45, 0)))
nodes = re.sub(r'name="(\w+)" translation="([^"]*)"', place, nodes)

# Spitze am CV i in einer Reihe aus n CVs: Bounding Sphere nach „BV neu berechnen“ ergibt das Basisgewicht
spikes = [(3, 1), (4, 1), (5, 1), (5, 2), (6, 2)]
# Terrain aus der Testmap T13 (mapUS-Kopie); ein selbstgebautes Minimal-Terrain lÃ¤sst GE 10.0.14 abstÃ¼rzen.
import re
src = open(os.path.join(out, '..', 'T13_terrain_brushes', 'mapUS.i3d'), encoding='latin-1').read()
terrain = re.search(r'    <TerrainTransformGroup .*?</TerrainTransformGroup>\n', src, re.S).group(0)
head = src[:src.index('<Shapes')]
head = re.sub(r'filename="(?!\$|[A-Za-z]:)', 'filename="../T13_terrain_brushes/', head)
new = ''.join(f'    <File fileId="{90000 + i + 1}" filename="{f}"/>\n' for i, f in enumerate(files))
head = head.replace('  </Files>', new + '  </Files>', 1).replace('  </Materials>', '    <Material name="surface_mat" materialId="90000" diffuseColor="1 1 1 1"/>\n  </Materials>', 1)
mine = re.sub(r'fileId="(\d+)"', lambda m: f'fileId="{90000 + int(m[1])}"', nodes).replace('materialIds="2"', 'materialIds="90000"').replace('nodeId="', 'nodeId="90')
open(os.path.join(out, 'T27_probe.i3d'), 'w', newline='\n', encoding='latin-1').write(
    head + '<Shapes>\n' + surf('S1geo', 1, 4, 3, S1) + ''.join(surf(f'C{n}{i}geo', 100 + n * 10 + i, n, 3, [(x * 0.1, 100 if x == i else 0, z * 0.1) for z in range(3) for x in range(n)]) for n, i in spikes) + '  </Shapes>\n\n  <Scene>\n' + terrain + mine + ''.join(shape(f'C{n}{i}', 9100 + n * 10 + i, 100 + n * 10 + i, (0, 0, 0)).replace('materialIds="2"', 'materialIds="90000"') for n, i in spikes) + '  </Scene>\n\n  <ProceduralPlacement unprocessedHeightMapFileId="90009">\n    <Types>\n      <Type name="defaultFoliage">\n      </Type>\n    </Types>\n    <Objects>\n    </Objects>\n    <Rules>\n      <Rule name="HEIGHT" isMainRule="true" isEnabled="true" objectMinDistance="0" slopeStart="0" slopeEnd="90" >\n        <Script name="globalErosion.lua" >\n' + ''.join(f'          <Arg name="{n}" type="{t}" value="{v}" />\n' for n, t, v in [('exampleMask', 'mask', 'PG_Forest'), ('myManipulators', 'nodes', ''.join(f'90{i};' for i in range(30, 38))), ('iterations', 'int', '1'), ('minSlope', 'float', '1'), ('blendAmount', 'float', '1'), ('raindrops', 'int', '1'), ('erosionRate', 'float', '1'), ('depositionRate', 'float', '1'), ('friction', 'float', '1'), ('speed', 'float', '1')]) + '        </Script>\n      </Rule>\n    </Rules>\n  </ProceduralPlacement>\n\n</i3D>\n')
