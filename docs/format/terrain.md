# Terrain-Daten (FS25)

Status-Legende wie in `i3d-shapes.md`: **[V]** byte-identischer Roundtrip · **[GE]** im Editor bestätigt · **[H]** Hypothese.
Code: `research/terrain/`. Grundlage: Paint-a-Farm/grleconvert (Doku), hier korrigiert, wo nötig.

## Referenzierung in der .i3d
`<TerrainTransformGroup heightMapId=… heightScale="255" unitsPerPixel="1" patchSize="65" …>` mit `<Layers>`:
- Heightmap: `dem.png` 2049×2049, 16-bit grau. Höhe = v / 65535 · heightScale [H]
- Textur-Layer: `*_weight.png` 2048×2048, 8-bit grau (je Layer zwei Varianten 01/02)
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
- Offen [H]: genaue Interpolation der Engine zwischen Texeln (Dreiecksdiagonale) – für Editorzwecke irrelevant.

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
