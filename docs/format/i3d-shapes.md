# .i3d.shapes – Binärformat (Version 10, FS25)

Geometrie-Änderungen (Positionen, Normalen, Bounding Sphere) werden von GE korrekt dargestellt [GE, T1a].

**Abdeckung:** Sweep über alle 5061 `.i3d.shapes` des FS25-Basegames (`research/scan_all.py`): Container-Roundtrip
5061/5061 byte-identisch; parse → write byte-identisch für alle 82.446 Meshes, 4918 Splines und 36 NavMeshes (v7/v9/v10).
Einzig offener Payload-Teil: Baum-Zusatzdaten von Typ 4/5 (werden roh durchgereicht).
Rust-Port `crates/shapes` (2026-12-08): derselbe Sweep (`cargo test -p shapes --release -- --ignored`) liefert
5061/5061 Container, 5061/5061 typisiert parse → write → re-encrypt byte-identisch, 87.630/87.630 Entities
(inkl. 115+115 Baum-Entities Typ 4/5: v9 je 5, v10 je 110). mapUS lädt typisiert in ~0,1 s (Release).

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
**Seed 0 = unverschlüsselt** [GE, T1c]: Payload im Klartext wird gelesen; verschlüsselt mit Seed-0-Key dagegen nicht (T1).
Andere Seeds funktionieren (T1b: Seed 1). Basegame nutzt nur Seeds 1–255. GE vergibt beim Speichern einen neuen Seed.
Versionen im Basegame: v10 (4899 Dateien), v9 (123), v7 (39) = 5061.
Ältere FS22-Mods enthalten auch **v5**: Dort hat ein Subset nur die vier u32, keine `uvDensity` [V, 3 Meshes aus zwei
Mods byte-identisch, höchster Index = Vertexzahl − 1]. Beim Speichern in v10 werden die Dichten aus der Geometrie berechnet.

## 3. Entity-Typen
| type | Inhalt | mapUS |
|---|---|---|
| 1 | Shape (Mesh) | 3004 |
| 2 | Spline kubisch | 1125 |
| 3 | NavigationMesh | 4 |
| 4 | Tree-Shape LOD0: Mesh wie Typ 1, statt Attachments Baumdaten (roh) | 0 (Basegame: 115) |
| 5 | Tree-Attachments (Äste/Blätter): Mesh ohne Bounding Sphere, statt Attachments Baumdaten (roh) | 0 (Basegame: 115) |
| 6 | Spline linear | 150 |
| 7 | Spline-Oberfläche (NurbSurface) | 0 |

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
f32     vtxCompression                         // nur v ≥ 9; in mapUS immer 0.0
Subset[numSubsets]:
    u32 firstVertex, numVertices, firstIndex, numIndices
    f32 uvDensity  – je einer pro gesetztem UV-Flag (UV1..UV4)       // fehlt in v5 [V]; v6 ungeprüft
MaterialSlotName[numSubsets]: u16 len · char[len] · pad auf 2      // nur v ≥ 9 (oft len 0)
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
Typ 1:   u32 numAttachments · Attachment: u32 flags · (f32[3] falls flags&4) · i32 size · u8[size]
Typ 4/5: stattdessen Baumdaten bis Payload-Ende (Layout offen; Typ 5 vermutlich pro Subset = Ast eine Pivot-
         Transformation; Typ 4 hat Options-Bit 0x100000)
```

**Material-Slot-Name** (je Subset): Fahrzeug-XMLs adressieren darüber Materialien, z. B.
`<designConfiguration><material materialSlotName="configColorParts_mat">` (rx125: Subset 9 von `MergedMesh1`).
Byte-Roundtrip [V]; Semantik aus Basegame-Daten [H, kein GE-Test]. Editor: Material-Tab „Slot-Name“, Python
`ge.getMaterialSlotName`/`setMaterialSlotName`, Blender-Brücke `ge_slot` (`blender-bridge.md`).
`cargo run -p shapes --release --example shapes_info -- <datei> --slots` listet sie.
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
| 0x01000000 | „CPU Mesh“; gesetzt bei allen 40 geprüften `shadowFocusBox`- und 99 Emitter-Meshes des Basegames, fehlt es, meldet FS25 „Must be a shape and cpu mesh“; auch Laufflächen von Ställen (`navigation@shape`) brauchen es | V (Statistik + Spiel-Log), Wirkung der Korrektur im Spiel offen |
| 0x40000000 | unbekannt, nur zusammen mit 0x80000000 (Merged Meshes der Fahrzeuge) | – |
| 0x80000000 | noBindPose: Single-Blend-Vertices liegen bone-lokal | V (Geometrie, s. u.) |
Verteilung mapUS: 0x83 (1964), 0x3 (860), 0x87 (116), 0x1000083 (23), …

### Skinning / Merged Meshes [V Geometrie-Analyse 2026-12-13, GE-Vergleich offen]
`skinBindNodeIds` am Shape listet die Bones (nodeIds); der Bone-Index pro Vertex zeigt in diese Liste.
- **Merged Mesh** (`0x40|0x100|0x80000000`, z. B. `jaguar990TT_vis` = `0xC00001C3`, 78 Bones): Eintrag 0 ist der
  Shape selbst, die Vertices jedes Bones liegen **in dessen lokalem Raum** (Schwerpunkte der Bone-Gruppen ≈ 0, im
  Shape-Raum dagegen Meter daneben). Darstellung: Weltmatrix des Bones · Position. Ausblenden des Bones blendet das
  Teil aus [H].
- **Single Blend ohne 0x80000000** (`0x1C3/0x1C7`, 19× in mapEU, z. B. Schuppentüren): Vertices im Shape-Raum,
  Bind-Pose = Ausgangspose der Szene.
- **Gewichteter Skin** (`0x40` ohne `0x100`, z. B. `hoses`, 4 Gewichte): Vertices im Shape-Raum, Bind-Pose =
  Ausgangspose. Bones sind dort eigene `*_joint`-Nodes, Eintrag 0 ist nicht der Shape.
- Basegame-Sweep (`data/**/*.i3d.shapes`, 5061 Dateien): Skin ohne Single Blend 1382, Single Blend + 0x80000000
  1535 (davon 444 mit 0x40000000), Single Blend ohne 0x80000000 19.
- Editor: `render_sync::MergedShape` teilt Merged Meshes in Draw-Teile pro (Subset, Bone); die beiden anderen Fälle
  verformt `app::skinning` auf der CPU (Bind-Pose = Pose beim Öffnen der Map [H]). Teilen sich mehrere Shape-Nodes
  ein gewichtetes Mesh, sehen alle die zuletzt berechnete Verformung (gemeinsamer Vertexbereich).

### UV-Konvention [V, 2026-12-09]
- **V zeigt nach oben** (OpenGL/Maya): `v = 0` ist die *unterste* Bildzeile, DDS/PNG speichern die oberste Zeile
  zuerst. Sampling in wgpu/DX (Zeile 0 = `v = 0`) braucht daher `v' = 1 − v` (`render::geometry::gpu_uv`).
- Belege: (1) Nutzer-Bug „Schild zeigt Atlas-Gemisch, gespiegelte Schrift“; (2) UV-Overlay auf den Texturen:
  `signFerry02` (shapeId 970, `signSetDecal_diffuse`) – mit 1 − v liegen beide Quads exakt auf dem Ferry-Schild und
  dem „LAST TRIP“-Feld, ungespiegelt quer über die Schildgrenzen; `fence13Transparent` – Polygon umschließt mit
  1 − v das Ornament; (3) Test `render_sync::tests::map_us_uv_convention_hits_opaque_texels`: flächengewichtete
  Alpha-Abdeckung von 93 Alpha-Test-Subsets (Zäune, Laub, Netze, Decals) – 1 − v deutlich besser in 25, schlechter
  in 4 (Ø 62,8 % vs. 53,0 %). Ungespiegelt fiel der Test rot aus.
- Tangenten (0x080): `xyz` = dP/du, `w · (N × T)` = dP/dv bezogen auf die gespeicherte UV. Für die GPU wird `w`
  mit V gespiegelt (`render::geometry::gpu_tangent`).
- [H, stark gestützt; korrigiert 2026-12-09] `terrainDecal="true"`-Shapes verwenden **dieselbe** Konvention (1 − v):
  Farbe der Diffuse-Textur unter den Dreiecken (Test `terrain_decals::tests::map_us_terrain_decal_uv_convention`) –
  `parkingLineYellow` ist nur mit 1 − v gelb (Gelbanteil 0,30 vs. 0,00), `crossWalkLine` nur so weiß; `plasterDirt*`
  decken ungespiegelt 100 % ab (= volles Rechteck), gespiegelt 9–90 % (typischer Fleck). Die frühere Annahme
  „überwiegend ungespiegelt“ beruhte auf der Alpha-Deckung, die volle Rechtecke bevorzugt.

### Attachments (Physik-Daten, vorgekocht)
- **flags=1 → `tm` v3** (Magic `74 6D 03 00`): Triangle-Mesh-Collision (Bullet-BVH + Internal Edge Info). 701× [V]
- **flags=2 → `cm` v4** (Magic `63 6D 04 00`): Convex Hull für dynamische Körper (Margin, Masse, Hull-Punkte). 148× [H]
- Layout, Erzeugung und Verifikation: [`collision.md`](collision.md). Better GE kocht fehlende beim Speichern selbst.
- [GE] Fehlen sie, kocht GE beim Laden nach (Warnung „Mesh Cooking“) und schreibt sie beim Speichern neu – Ergebnis
  bis auf uninitialisierte Füllbytes im `tm` identisch zum Original (Test T2).

## 5. Spline (Typ 2/6) [V]
```
PartHeader · u32 flags1 (bit0 = geschlossen) · u32 numPoints · f32[3] points[n] · u32 flags2 (nur v10, bisher 0)
```
- [V GE-Skripte] `points` sind **Control Vertices** (lokal zum Shape-Node). Zu jedem CV gibt es einen **Edit Point** auf
  der Kurve (`getSplineEP(i)` für `i < getSplineNumOfCV`, `MapToolkitUtils.alignSplineToCollision`); GE zeigt EPs rot,
  CVs blau.
- [V GE-Test T10] Kubisch = uniforme kubische B-Spline, offen mit gespiegelten Phantompunkten `2·P0 − P1` /
  `2·Pn−1 − Pn−2` (Start = CV0, Ende = letzter CV), geschlossen periodisch: `EP_i = (P_{i-1} + 4·P_i + P_{i+1}) / 6`.
  Linear: Polygon durch die CVs. GE misst Längen per Sehnenzug (~32 Sehnen/Segment, [H]). Umsetzung `scene::spline`.

## 6. NavigationMesh (Typ 3) [V] – identisch in v7/v9/v10, Recast-artig
Erzeugung: [navmesh.md](navmesh.md)
```
PartHeader
f32 cellSize (0.15) · f32 cellHeight (0.2)
f32[3] bbMin · f32[3] bbMax
u32 numVerts · u32 numPolys · u32 numPolyVerts (= Summe aller Polygon-Eckenzahlen)
f32[3] verts[numVerts]
Poly[numPolys]: u32 n · u16 vertexIdx[n] · u16 neighbourPoly[n]   // pro Kante Nachbar-Polygon, 0xFFFF = Rand
```

## 6b. Spline-Oberfläche (Typ 7) [V, GE 10.0.14, v10]
```
PartHeader · u32 numU · u32 numV · f32[3] cv[numU * numV]   // zeilenweise, u läuft zuerst
```
- Gibt es keine externe Shapes-Datei, steht dasselbe als `<NurbSurface name shapeId numU numV>` mit `<cv p="x y z"/>` im
  `<Shapes>`-Block der i3d. Der GE liest beides; mit externer Datei schreibt er beim Speichern Typ 7. Better GE ebenso.
- Trotz des Namens eine **Bézier-Fläche** vom Grad `numU − 1` × `numV − 1` [V, Vertices < 0,1 mm]. Der GE unterteilt u in
  `16 · numV` und v in `16 · numU` Schritte. Umsetzung `scene::spline_surface`.
- Mindestens 3 CVs je Richtung (GE-Meldung). Entf löscht die Spalte (U), Shift+Entf die Zeile (V) des gewählten CV [V].
  Einfg und Shift+Einfg fügen eine ein; Lage der neuen Reihe (Mitte zum nächsten CV) [H].

