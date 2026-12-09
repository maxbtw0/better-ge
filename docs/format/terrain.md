# Terrain-Daten (FS25)

Status-Legende wie in `i3d-shapes.md`: **[V]** byte-identischer Roundtrip · **[GE]** im Editor bestätigt · **[H]** Hypothese.
Code: `research/terrain/`. Grundlage: Paint-a-Farm/grleconvert (Doku), hier korrigiert, wo nötig.

## Referenzierung in der .i3d
`<TerrainTransformGroup heightMapId=… heightScale="255" unitsPerPixel="1" patchSize="65" …>` mit `<Layers>`:
- Heightmap: `dem.png` 2049×2049, 16-bit grau. Höhe = v / 65535 · heightScale [H]
- Textur-Layer: `*_weight.png` 2048×2048, 8-bit grau (je Layer zwei Varianten 01/02), siehe „Textur-Layer“
- `<InfoLayer name fileId numChannels>` mit `<Group firstChannel numChannels>` / `<Option value name>` → `.grle`
- `<DetailLayer densityMapId numDensityMapChannels compressionChannels …>` und `<FoliageMultiLayer densityMapId numChannels
  numTypeIndexChannels compressionChannels>` → `.gdm`. `compressionChannels` = Kanalgrenze der Kompressionsbereiche
  im GDM-Header, `numTypeIndexChannels` = GDM-Header-Byte 13 [H, passt bei allen mapUS-Dateien]

## Terrain-Lage im Weltraum (Heightmap → Geometrie)
Gemessen an mapUS (`crates/app/src/loader.rs`, Test `map_us_full_load_and_terrain_alignment`): Für alle 14.771
ReferenceNodes (Bäume, Placeables) wird Objekt-y mit der bilinear interpolierten Terrainhöhe an (x, z) verglichen.
- **[H, stark gestützt] Zentriert um den Ursprung des TerrainTransformGroup:** Texel `(px, pz)` liegt bei
  `x = (px − (W−1)/2) · unitsPerPixel`, `z = (pz − (H−1)/2) · unitsPerPixel`; Bildspalte → +x, Bildzeile (von oben)
  → +z. mapUS: 2049² Texel, unitsPerPixel 1 → x, z ∈ [−1024, 1024].
- **[H, stark gestützt] Höhe = v / 65535 · heightScale** (mapUS heightScale 255), lokal +y, danach Weltmatrix des
  TerrainTransformGroup.
- Messwerte (Median |y − h|, Anteil < 0,5 m): zentriert **0,001 m / 88,8 %**; z gespiegelt 19,0 m / 2,5 %;
  x gespiegelt 8,4 m / 5,1 %; x/z vertauscht 13,1 m / 3,3 %; Ecke im Ursprung 20,1 m / 1,6 %.
  Die übrigen ~11 % sind Objekte, die bewusst nicht auf dem Boden stehen (Dächer, Brücken, Masten-Teile …).
- Offen [H]: genaue Interpolation der Engine zwischen Texeln (Dreiecksdiagonale) – für Editorzwecke irrelevant:
  An den bodennahen Nicht-Decal-Meshes von mapUS (Straßenbahn, Bodenteiler, Holzschnitzel …, 7,8 Mio. Punkte) liegen
  mit Diagonale (x+1, z)–(x, z+1) 11,1 % > 1 cm unter dem Terrain, mit (x, z)–(x+1, z+1) 11,2 % – kein Unterschied
  (Test `terrain_decals::tests::map_us_decal_clearance_probe`). Wir verwenden die erste.

## Terrain-LOD im Editor (`crates/render/src/terrain.rs`)
- Quadtree aus Chunks à 64 × 64 Quads, Stride 2^Stufe; Schürzen gegen Risse zwischen Stufen.
- Unterteilung, wenn Abstand < Chunkgröße · `detail` **oder** Höhenfehler der Stufe > Abstand · 0,006 / `detail`
  (Standard detail 2 → ≈ 2,6 px bei 1000 px Bildhöhe und 60° FOV). Höhenfehler je Knoten = größte Abweichung der
  Stride-s-Oberfläche von der vollen Heightmap, exakt (die Stride-1-Triangulierung verfeinert jede gröbere, Maxima
  an den Texeln), beim Laden berechnet. Test `lod_selection_bounds_screen_space_height_error` (vorher rot: 3,3 m
  Fehler bei 512 m Abstand).
- mapUS Knotenfehler (p50 / p95 / max): Stride 2 0,77 / 3,7 / 16,1 m, Stride 4 2,6 / 12,0 / 24,6 m, Stride 8
  4,5 / 21,1 / 28,9 m – steile Kanten (Gräben, Böschungen) machen grobe Stufen schnell sichtbar.
- Wirkung auf bodennahe Meshes (Anteil > 1 cm unter der gezeichneten Oberfläche): Stride 1 11,1 %, 2 11,7 %,
  4 12,6 %, 8 13,2 %, 16 15,1 % – der Rest liegt an den Modellen selbst (auch bei voller Auflösung).

## Textur-Layer (`<Layers>`) und Weight-Maps
Analyse: Tests `terrain::weights::tests::map_us_weight_sums`, `scene::terrain_layers::tests::map_us_layers`,
Code: `crates/scene/src/terrain_layers.rs` (Parsing), `crates/terrain/src/weights.rs` (Packing),
`crates/render/src/shaders/terrain.wgsl` (Darstellung).
```xml
<Layer name="grass01" detailMapId="25" normalMapId="26" heightMapId="27" displacementMapId="28" unitSize="2"
       displacementMaxHeight="0.25" blendContrast="0.2" … weightMapId="24" attributes="…"/>
<OverlayLayer type="groundDetail" name="cultivated01" …/>      <!-- Feld-Bodentypen (densityMap_ground) -->
<CombinedLayer name="GRASS" layers="grass01;grass02" noiseFrequency="2"/>
<CombinedOverlayLayer name="cultivated" type="groundDetail" layers="cultivated01;cultivated02"/>
```
- mapUS: **86 `<Layer>`** (43 Paare `xx01`/`xx02`), 43 `<CombinedLayer>`, 37 `<OverlayLayer>`, 21 `<CombinedOverlayLayer>` [V].
- Texturen (alle über `<File>`, `.png` → `.dds`): `detailMapId` = Diffuse (BC7 sRGB 1024², Alpha unbekannt),
  `normalMapId` = Normal Map (BC1 1024², RG = XY), `heightMapId` = Höhe (BC4 512²), `displacementMapId` (BC4 32²,
  ungenutzt) [V für mapUS]. Einige Layer verweisen auf Texturen von mapAS.
- `unitSize` = Kachelgröße der Detailtextur in m (mapUS 1,5–8) [H, visuell plausibel].
- **Jeder `<Layer>` hat eine eigene Weight-Map** (`weightMapId` → `*_weight.png`, 8-bit grau, 2048² bei 2049²-Heightmap),
  auch die 01/02-Varianten eines CombinedLayers [V].
- **[V] mapUS-Weights sind eine geditherte Index-Karte:** an *jedem* der 4.194.304 Texel hat genau *ein* Layer das
  Gewicht 255, alle anderen 0 (Summe überall 255, nie 0, nie dazwischen). „Alle Weight-Maps zusammen ergeben die
  komplette Karte“ stimmt also exakt. 6 Layer sind leer (grassFreshMiddle01/02, rockFloorTilesPattern01/02,
  asphaltDusty01/02).
- **CombinedLayer [V Daten, H Bedeutung]:** die Aufteilung zwischen 01 und 02 ist bereits in die Weight-Maps
  eingebacken – an jedem Texel eines Combined-Bereichs ist entweder 01 oder 02 gesetzt (≈ 50/50, räumlich als
  Rauschmuster aus Flecken von 1–10 m). `noiseFrequency` wirkt also beim Malen im GE (Pinsel verteilt auf die
  Varianten), nicht beim Rendern. Übergänge zwischen verschiedenen Layern sind ebenfalls gedithert.
- Weiche Übergänge im GE entstehen daher erst beim Rendern [H]: bilineare Gewichte der 2×2 Nachbartexel +
  Höhen-Blending mit der `heightMap` der Layer (Steinchen „ragen“ ins Gras), Schärfe über `blendContrast`.
- Lage [H]: die Weight-Map überdeckt dieselbe Fläche wie die Heightmap (2048 m), Texel `(wx, wz)` hat sein
  Zentrum bei `x = (wx + 0,5) · 2048/W − 1024` (analog z).
- Terrain-Attribute `lodBlendStart="200" lodBlendEnd="300" lodTextureSize="2048"` [H]: Entfernung, ab der GIANTS die
  Detailtexturen in eine vorberechnete Farbtextur (2048²) überblendet. Wir machen dasselbe (s. u.).
- Texel ohne jedes Gewicht (kommt in mapUS nicht vor): Standard-Layer, wählbar (Ansicht → Terrain), Standard
  „erster Layer, dessen Name mit grass beginnt“ (mapUS: grass01) – eigene Festlegung, nicht GE-verifiziert.

### Darstellung im Editor (`crates/render/src/shaders/terrain.wgsl`)
- Weight-Maps werden beim Laden (Hintergrund-Thread, mapUS ≈ 30–150 ms laden + 35 ms packen) zu **Top-4 pro Texel**
  gepackt: RGBA8-Uint-Index + RGBA8-Gewicht (8 Byte/Texel = 32 MB statt 86 × 4 MB = 344 MB). Index 255 =
  Standard-Layer (Fallback wählbar ohne Neupacken). Die Shader-Schleife läuft nur über so viele Slots, wie die Map
  braucht (mapUS: 1).
- Pixel: `textureGather` der 2×2 Nachbartexel → bis zu 4 Layer mit bilinearen Gewichten; nur wenn > 1 Layer: Höhen
  sampeln, Schlüssel `w + h · 1,0`, Übergangsbreite `0,02 + 0,12 · (1 − blendContrast)` [H, visuell abgestimmt];
  Diffuse/Normal nur für Layer mit Anteil > 0. Detail-Normalen (Rahmen T = +x, B = +z, Grün wie bei Meshes) auf die
  Terrain-Normale.
- Ferne: Farbkarte (gewichtete Mittelfarbe der Layer aus deren Vorschaubild, 2048² mit Mips, sRGB), Überblendung
  zwischen `lodBlendStart` und `lodBlendEnd` → kein Flimmern der Index-Karte in der Ferne.
- Layertexturen liegen im Material-Binding-Array (gleiches Laden/Cache wie Materialien, beliebige Größen/Formate).
  Ohne Binding-Arrays: nur Farbkarte bzw. einfarbig.
- Offen: `OverlayLayer`/`groundDetail` (Feld-Bodentypen aus densityMap_ground.gdm), `displacementMap`,
  Bedeutung des Diffuse-Alpha, exakte GE-Blendformel.

## GRLE (Info-Layer) [V] – 46/46 Basegame-Dateien byte-identisch
```
0   char[4] "GRLE"
4   u16 version (1)
6   u16 width/256
8   u16 0
10  u16 height/256
12  u8  0
13  u8  channels (1)
14  u8[3] 0
17  u32 payloadSize
21  RLE-Payload
```
RLE: Wert, der sich wiederholt → zweimal schreiben + (Lauflänge−2) als Zählbytes (jedes 0xFF addiert 255, das
erste Byte ≠ 0xFF schließt ab). Einzelwert → einmal schreiben. Pixel zeilenweise.
(Die Community-Doku beschreibt 20 Byte Header + „Skip-Byte“; tatsächlich liegt payloadSize bei Offset 17.)

## GDM (Density Maps) [V] – 20/20 Basegame-Dateien byte-identisch
```
'"MDF' (FS25):  char[4] · u32 version(0) · u8 dimLog2 · u8 chunkLog2 · u8 maxPaletteBits(2) · u8 numChannels
                · u8 numRanges · u8 typeIndexChannels · u8[2] 0 · u8 bounds[numRanges−1]
'!MDF' (alt):   char[4] · u8 dimLog2 · u8 chunkLog2 · u8 maxPaletteBits · u8 numChannels · u8 numRanges · bounds
Größe = 1 << (dimLog2+5), Chunk = 1 << chunkLog2 (32)
Für jeden Chunk (zeilenweise), für jeden Kompressionsbereich ein Block:
    u8 bitDepth · u8 paletteCount · u16 palette[paletteCount] · bitmap (chunk² · bitDepth / 8, LSB zuerst)
```
Encoder-Regeln (für byte-identisches Schreiben nötig):
- 1 Wert → bitDepth 0, Palette [v]
- ≤ 2^maxPaletteBits Werte → Palette, bitDepth = ceil(log2(n)), **Palettenreihenfolge = Reihenfolge des ersten
  Auftretens** im Chunk (nicht sortiert)
- sonst → keine Palette, **bitDepth = Kanalbreite des Bereichs** (nicht minimal nötige Bits)
Endwert eines Pixels = Bereichswerte zusammengesetzt (Bereich 0 in den unteren Bits).

## Rust-Implementierung (`crates/terrain`)
Portierung von `research/terrain/` [V]: Basegame-Sweep (`cargo test -p terrain --test roundtrip -- --ignored`)
GRLE 46/46, GDM 20/20 byte-identisch; 4096²-GDM dekodieren ≈ 40 ms, kodieren ≈ 90 ms (opt-level 2, ein Thread).
- `Grle` / `Gdm`: Header-Metadaten vollständig (inkl. reservierter Bytes) + Bild als `Grid` (GDM: u8/u16/u32 je nach
  `numChannels`), Bitfeld-Zugriff `get_bits/set_bits(x, y, firstChannel, numChannels)`.
- GDM-Encoder chunkweise; `GdmChunkCache` (aus `Gdm::decode_with_cache` mit Originalbytes oder `build`) kodiert nach
  `mark_dirty_rect` nur geänderte Chunks neu.
- `!MDF` nur synthetisch getestet (im FS25-Basegame keine Datei vorhanden).

## Cache-Dateien – offen
- `*.terrain.lod.type.cache` 8.388.620 B = 12 B Header + 2048²·2 [H]
- `*.terrain.nmap.cache` 8.388.608 B = 2048²·2 (Normal Map?) [H]
- `*.terrain.occluders.cache` – unbekannt
GE erzeugt alle drei beim Speichern [GE, T3]. Nach Änderung nur von densityMap_ground: `lod.type` ändert sich lokal
(97 von 2048 4k-Blöcken), `nmap` und `occluders` identisch → lod.type hängt am Detail-/Bodenlayer, nmap an der Heightmap [H].
Für unseren Editor: Caches dürfen fehlen bzw. veraltet sein, GE/Spiel erzeugen sie neu [H für das Spiel].
