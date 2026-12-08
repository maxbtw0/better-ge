# .i3d.shapes – Binärformat (Version 10, FS25)

Status-Legende: **[V]** verifiziert per Byte-Roundtrip an mapUS (4283 Entities) · **[GE]** im GIANTS Editor bestätigt · **[H]** Hypothese

Alle Zahlen little endian (ab Version 4). Version 2–3 sind big endian (nicht relevant für FS25).

## 1. Datei-Header (unverschlüsselt) [V]
```
u8 version (=10)   u8 0   u8 seed (0..255)   u8 0
```

## 2. Verschlüsselung [V]
Salsa20-artiger Stream-Cipher, 64-Byte-Blöcke, 10 Doppelrunden. Schlüssel = 16 u32 aus einer festen Tabelle
(256 Seeds × 16 Wörter, `research/i3dshapes/cipher_keys.py`), Wort 8/9 = 64-bit-Blockzähler.
Keystream-Wort j = key[j] + rounds(key)[j]. Ver- und Entschlüsselung identisch (XOR).

**Wichtige Eigenheit:** Jeder Lese-/Schreibaufruf beginnt beim aktuellen Blockzähler und rückt ihn um
`ceil(len/64)` vor. Ein 4-Byte-int verbraucht also einen ganzen 64-Byte-Keystream-Block. Die Aufrufgranularität
ist Teil des Formats:
```
[call] i32 entityCount
pro Entity: [call] i32 type · [call] i32 size · [call] u8[size] payload
```
Unsere Neuverschlüsselung der mapUS ist byte-identisch zum Original [V]. GE liest unsere Dateien mit Seed 207 [GE, T2].
Seed 0 wurde von GE nicht gelesen (T1); Basegame nutzt nur Seeds 1–255. GE vergibt beim Speichern einen neuen Seed.
Versionen im Basegame: v10 (4897 Dateien), v9 (123), v7 (39).

## 3. Entity-Typen
| type | Inhalt | mapUS |
|---|---|---|
| 1 | Shape (Mesh) | 3004 |
| 2 | Spline kubisch | 1125 |
| 3 | NavigationMesh | 4 |
| 4 | Tree-Shape LOD0 (Community: wie 1 + Trailer) | 0 |
| 5 | Tree-Attachments (wie 1, ohne Bounding Volume) | 0 |
| 6 | Spline linear | 150 |

Jede Payload beginnt mit dem Part-Header [V]:
```
i32 nameLen · char[nameLen] name (latin-1) · pad auf 4 · u32 id   // id == shapeId im .i3d-XML
```
Zuordnung zur XML ist 1:1: `<Shape shapeId>` (87.328 Nodes → 3004 Meshes, Instanzierung über die shapeId) und `<NavigationMesh shapeId>` [V].

## 4. Shape (Typ 1) [V]
```
PartHeader
f32[4]  boundingSphere (cx, cy, cz, r)       // Typ 5: fehlt. r = max. Abstand der Vertices zum Zentrum (eng)
u32     numCorners (Indexanzahl = 3 × Dreiecke)
u32     numSubsets
u32     numVertices
u32     options                                // Bitfeld, s.u.
f32     vtxCompression                         // in mapUS bei allen 3004 Shapes 0.0
Subset[numSubsets]:
    u32 firstVertex, numVertices, firstIndex, numIndices
    f32 uvDensity  – je einer pro gesetztem UV-Flag (UV1..UV4)
MaterialSlotName[numSubsets]: u16 len · char[len] · pad auf 2
pad auf 4
indices: u16[numCorners] (u32 wenn numVertices > 65536)
pad auf 4
f32[3]  positions[numVertices]
f32[3]  normals             (opt 0x001)
f32[4]  tangents            (opt 0x080)
f32[2]  uv0..uv3            (opt 0x002/0x004/0x008/0x010)
f32[4]  vertexColor         (opt 0x020)
skin    (opt 0x040):  wenn 0x100 (single blend) → u8 boneIdx[n]   sonst f32[4] weights[n] + u8[4] idx[n]
f32     generic[n]          (opt 0x200)
u32     numAttachments
Attachment: u32 flags · (f32[3] falls flags&4) · i32 size · u8[size]
```
Padding-Bytes sind 0. Indizes sind 0-basiert (die +1 im Community-Tool ist ein OBJ-Artefakt).

### Options-Bits
| Bit | Bedeutung | Status |
|---|---|---|
| 0x001 | Normals | V |
| 0x002–0x010 | UV-Sets 1–4 | V |
| 0x020 | Vertex Color | V |
| 0x040 | Skinning | V |
| 0x080 | Tangents | V |
| 0x100 | Single Blend Weights (Merge Groups) | V (Layout) |
| 0x200 | Generic Value | V |
| 0x01000000 | „CPU Mesh“ | H (Community) |
| 0x80000000 | noBindPose (MergeGroup-Vertices bone-lokal) | H (Community) |
Verteilung mapUS: 0x83 (1964), 0x3 (860), 0x87 (116), 0x1000083 (23), …

### Attachments (Physik-Daten, vorgekocht)
- **flags=1 → `tm` v3** (Magic `74 6D 03 00`): Triangle-Mesh-Collision. Header `magic, totalSize, numVerts, numIndices`,
  dann f32[3] Vertices (dedupliziert), u16 Indizes, AABB, danach quantisierter BVH (Knotenformat offen). 701× [H]
- **flags=2 → `cm` v4** (Magic `63 6D 04 00`): Convex Hull für dynamische Körper. `magic, numVerts`, Masse/Volumen-
  und Trägheitswerte, dann Hull-Vertices **nach innen versetzt um die Margin** (z. B. 0.0525 → 0.042). 148× [H]
- [GE] Fehlen sie, kocht GE beim Laden nach (Warnung „Mesh Cooking“) und schreibt sie beim Speichern neu – Ergebnis
  bis auf vermutlich uninitialisierte Padding-Bytes im `tm`-BVH identisch zum Original.

## 5. Spline (Typ 2/6) [V]
```
PartHeader · u32 flags1 (bit0 = geschlossen) · u32 numPoints · f32[3] points[n] · u32 flags2 (bisher 0)
```

## 6. NavigationMesh (Typ 3) – offen
```
PartHeader · f32 0.15 · f32 0.2 · f32[3]? · … · u32 a, u32 b, u32 c (z. B. 164/139/448) · …
```
Vermutlich Zellgröße/-höhe, Bounds, Vertex-/Polygon-Zählungen. Noch zu analysieren.
