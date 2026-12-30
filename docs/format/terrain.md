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
- **CombinedLayer [V Daten]:** die Aufteilung zwischen 01 und 02 ist bereits in die Weight-Maps
  eingebacken – an jedem Texel eines Combined-Bereichs ist entweder 01 oder 02 gesetzt (≈ 50/50, räumlich als
  Rauschmuster aus Flecken von 1–10 m). Übergänge zwischen verschiedenen Layern sind ebenfalls gedithert.
- **[V] GIANTS rendert genau diese Index-Karte – 01/02 bleiben getrennte Layer:** `terrainShader.xml`
  (`$data/shaders`, Basis-Terrain: `getIndicesAndWeights(lodTypeMap …)` → `readMaterialLayerColor(indices.x/y/z)`)
  liest je Texel *einen* Layer-Index aus der `lodTypeMap`; das ist `*.terrain.lod.type.cache` (12 B Header +
  2048² × 2 Byte): **Byte 0 = Index des Layers mit Gewicht 255, an allen 4.194.304 Texeln identisch zu unserer
  Index-Karte** (Test `terrain::weights::tests::map_us_lod_type_cache_is_dithered_index`), Byte 1 = LOD-Index der
  Fern-Farbtextur `lodDiffuseMap` (mapUS: an 99,8 % der Texel 255 = keine). Es gibt also beim Rendern **kein**
  Zusammenfassen der Varianten und kein Rauschen über `noiseFrequency` – das Rauschen (`noiseScale`) im Shader gilt
  nur den Feld-Bodentypen (Detail-/Fill-Layer). `noiseFrequency` wirkt damit beim Malen im GE [H].
  (Frühere Hypothese aus dem Händler-Bug „GIANTS summiert 01+02 und mischt per Rauschen“: widerlegt.)
- **Weiche Übergänge entstehen beim Rendern [V, Verhalten der Engine 10.0.14]:** Die 2×2 Nachbartexel bilden zwei
  Dreiecke. Die Diagonale verbindet das Eckenpaar mit dem kleineren Indexabstand, bei gleichem Feldboden das mit dem
  kleineren Spray-Abstand. Höchstens drei Layer pro Pixel. Aus dem linearen Gewicht `l`, dem **Alpha der Diffuse Map** `a`
  (nicht der `heightMap`) und `c` = `blendContrast` folgt `w = l + (a − 0,5) · 1,9 · (0,5 − |l − 0,5|)`; danach zählt nur,
  was höchstens `c · max w` unter dem größten Wert liegt, linear auf 0…1 gestreckt und auf Summe 1 gebracht.
- **Rauheit [V]** = 1 − Blaukanal der Normal Map. Die Neigung aus Rot/Grün wird auf die Terrain-Normale addiert.
  Porosität = `porosityAtZeroRoughness` + Rauheit · `porosityAtFullRoughness` (für Nässe).
- **dirtValue [V Shader-Code]:** Albedo × `(noise − 0,5) · 0,5 + 1` mit `noiseMap` =
  `$data/maps/textures/terrain/terrainNoise.dds` (1024², BC4), UV = Terrain-UV (0…1) × 8,2 → großflächige,
  weiche Helligkeitswolken (0,75…1,25) – das „gewolkte“ Aussehen im GE.
- Ferne [V Shader-Code]: `terrainDistanceWeight` mischt die Detailtextur mit sich selbst bei 1/10 der Kachelung
  (gegen Kachelmuster); nicht umgesetzt.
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
- Pixel: ein Layer je Texel, Dreieck und Überblendung wie oben. CPU-Referenz mit Tests: `crates/terrain/src/blend.rs`
  (Shader und Referenz müssen gleich bleiben). Tragen mehrere Layer zu einem Texel bei, wählt ein fester Zufallswert nach
  Gewicht einen aus [H]. Danach dirtValue (s. o.). Glanz aus dem Blaukanal der Normal Map, Lichtformel wie bei Meshes.
  Height-Maps der Layer werden nicht geladen. Das Displacement mischt weiterhin bilinear.
- **Händler-Bug (Nutzer, 2026-12-09):** Parkplatz „Axle & Tractor“ (Welt ≈ −120, −165; asphalt01/02 +
  asphaltTwigs01/02 gedithert) zeigte hart abgegrenzte 1-Texel-Blöcke. Ursache: alte Formel `Schlüssel = w + h`,
  Übergangsbreite 0,116 → praktisch harter Wechsel an jeder Texelgrenze, sobald die Layer gleich hoch sind (die
  Asphalt-Height-Maps sind fast flach, σ = 3,5/255), außerdem sprang ein Layer mit Gewicht ≈ 0 bei größerer Höhe
  voll durch. Zwischenlösung war eine weiche Nachbildung. Seit die Engine-Formel bekannt ist: Der Übergang ist
  tatsächlich schmal, folgt aber dem Alpha der Diffuse Map (asphalt σ 0,19, asphaltTwigs 0,37) und damit der Struktur
  statt der Texelkante. Test `terrain::blend::tests::border_follows_the_texture_not_the_texel_edge`.
- Ferne: Farbkarte (gewichtete Mittelfarbe der Layer aus deren Vorschaubild, 2048² mit Mips, sRGB), Überblendung
  zwischen `lodBlendStart` und `lodBlendEnd` → kein Flimmern der Index-Karte in der Ferne.
- Layertexturen liegen im Material-Binding-Array (gleiches Laden/Cache wie Materialien, beliebige Größen/Formate).
  Ohne Binding-Arrays: nur Farbkarte bzw. einfarbig.
- Offen: `terrainDistanceWeight`, Porosität je Layer (fest 0,9 + Rauheit wie in mapUS), Überblendung des Displacements. Feldboden: s. u.

### Bodentexturen verwalten (Fenster „Ground Textures“)
Code: `crates/scene/src/ground_textures.rs`, UI `crates/app/src/panels/ground_textures.rs`.
- Anlegen: neue `<Layer>` hinter den letzten (bestehende Indizes bleiben), Weight-Map `<ordner>/<name>_weight.png` im Ordner
  der vorhandenen, leer, wird beim Speichern geschrieben; bei mehreren Varianten zusätzlich `<CombinedLayer>` [H: GE-Test offen].
- Löschen: `<Layer>`, CombinedLayer-Eintrag und Weight-`<File>` entfernen; Indizes in den gepackten Weights rücken nach,
  Fläche geht an die Ersatz-Textur (Varianten in Rauschflecken). Weight-Datei wird beim Speichern an derselben Stelle
  gelöscht (nie in geschützten Pfaden). Ein Undo-Schritt (`RasterDelta::WeightLayout`).
- Basegame-Vorlagen: `<Layers>` von `maps/*/map*.i3d` (mapUS 43, mapEU 19, mapAS 50 CombinedLayer) samt Einstellungen,
  dazu übrige `*_diffuse` aus `maps/*/textures/terrain`. `<LayerAttributes>` sind in allen drei Maps gleich
  (color, softness, materialId, aiDriveCost) [V].

## Feldboden (`DetailLayer` mit `groundDetail`, densityMap_ground)
Siehe [Die elf Bodenkanäle](ground-detail.md) für die vollständige Wertetabelle, den
Winkelcode 7, die temporäre Spray-Maske, die Lua-Zugriffe und den interaktiven Rechner.

Code: `crates/scene/src/terrain_layers.rs` (`OverlayLayer`, `CombinedOverlayLayer`, `GroundDetailDef`),
`crates/app/src/terrain_tex.rs` (`ground_descs`, Laden), `crates/render/src/terrain_textures.rs` (GPU),
`crates/render/src/shaders/terrain.wgsl` (`ground_detail`). Testmap: T9 (`docs/ge-tests.md`).
```xml
<OverlayLayer type="groundDetail" name="plowed01" detailMapId normalMapId heightMapId displacementMapId unitSize="2.65"
              displacementMaxHeight="0.25" blendContrast="0.5" noiseScale="0.5" …/>
<CombinedOverlayLayer name="plowed" type="groundDetail" layers="plowed01;plowed02" customLayer="plowShare"/>
<DetailLayer name="terrainDetail" densityMapId="614" numDensityMapChannels="11" combinedValuesChannels="0 4 0;4 3 0;7 3 0;10 1 0"
             channelOverlayTypes="groundDetail;;spray" viewDistance="75" blendOutDistance="5">
  <Group name="GroundType" firstChannel="0" numChannels="4"> <Option value="1" name="Stubble Tillage"/> … </Group>
  <DistanceTexture match="1;*;0" fileId="615"/>  <!-- match = Typ;Winkel;Spray, * = beliebig -->
</DetailLayer>
```
- Kanäle (mapUS, = `maps_fieldGround.xml`) [V Daten]: Typ 0–3, Winkel 4–6, Spray 7–9, Wasser 10. Die Gruppen von
  `combinedValuesChannels` sind positional Typ/Winkel/Spray/Wasser (GIANTS `terrainDetailShifts` x/y/z/w) [V Shader-Code].
- **Wert → Layer [H, gestützt]:** Typwert v = der v-te `CombinedOverlayLayer` vom Typ `channelOverlayTypes[0]`
  (`groundDetail`) in Dokumentreihenfolge, Spraywert v = der v-te vom Typ `spray`. In mapUS stimmen alle 15 Typnamen
  und 6 Spraynamen in Reihenfolge mit `maps_fieldGround.xml` überein (Test `scene::terrain_layers::tests::map_us_layers`).
  GE-Bestätigung: T9.
- Winkel [V Shader-Code `applyRot`]: UV um Wert / (1 + Maske) · π gedreht (3 Bit → 22,5°-Schritte, 0–157,5°), Normalen
  um −Winkel. Die i3d-Optionsnamen („-22.5 Degrees“ … „-177.5 Degrees“) passen nicht exakt dazu; Drehsinn gegenüber dem GE
  im GE-Vergleich T9 unauffällig.
- Spray [V Shader-Code `processSpray`]: Diffuse des Spray-Layers (eigene Kachelung, ungedreht) per dessen Alpha
  über den Boden; Spraytyp 3 (Gülle) zusätzlich nach Höhe (`getManureLerpFactor`, sammelt sich in Senken).
- Rand zum Grundterrain [V Shader-Code]: Gewicht der Feldboden-Texel + (Rauschen − 0,5) · 2 · `noiseScale`, geschärft
  `saturate((w − 0,25) / 0,5)`; Rauschen = `noiseMap` mit Terrain-UV · 192. Innerhalb des Feldbodens Höhen-Blending wie
  beim Grundterrain (Diffuse-Alpha, `blendContrast`).
- Varianten 01/02 [H]: welche Variante die Engine wo zeigt, steht nicht im Shader-Code (`getDetailIndicesAndWeights`
  liegt im verschlüsselten Kern). Wir mischen per prozeduralem Rauschen mit ~32-m-Flecken (in Vertex- und Fragment-Shader
  gleich, damit Displacement und Textur zusammenpassen).
- **Relief [V Shader-Code, H Maßstab]:** GIANTS verschiebt die Geometrie (`DisplacementLayer` mapUS
  `viewDistance="25" blendOutDistance="5" maxHeight="0.2"`, `terrainDisplacementMap`) und nutzt die `heightMap` zusätzlich
  für Parallax (`processHeightmapPixel`, 0,5 = neutral). Displacement-Maps der Overlays [V Daten]: BC4 32², flache Böden
  ≈ 0,5 (±0,05), `ridge*`/`ridgeSown*` je Kachel 4 Dämme: 6 Texel 0,9 (Krone) + 2 Texel 0,2 (Rinne), `plowed` 0,27–0,53,
  `plowShare` 0. GE-Bild (Nutzer, 2026-12-10, Ridge (Sown)): runde Dämme, schmale tiefe Rinnen, an Winkelgrenzen gezackt.
  **Wir:** Terrain-Chunks näher als die Sichtweite werden unter Stride 1 bis 0,125 Texel (bei mapUS 0,125 m) verfeinert
  (`TerrainData::select_chunks_fine`, feine Punkte exakt auf der Stride-1-Oberfläche); der Vertex-Shader verschiebt um
  (Wert · 2 − 1) · `displacementMaxHeight` [H] (Dämme −0,15…+0,2 m), gewichtet wie der Feldboden (2×2 Ground-Texel,
  Winkel, Variante), volle Höhe bis Sichtweite − Ausblendstrecke, Normalen aus dem Gradienten. Zwischen den 32²-Texeln
  Smoothstep statt linear (runde Kanten, Extremwerte bleiben) [H, nach GE-Bild]. Parallax Occlusion Mapping (10–28 Schritte)
  nur außerhalb des Displacement-Bereichs, bis 60 m. Regler „Feldboden-Relief“ (Ansicht) skaliert beides.
  **Höhenmaßstab (Wert · 2 − 1) · displacementMaxHeight ist nicht verifiziert** (Nutzer 2026-12-10: „nicht ganz optimal,
  sieht optisch aber gut aus“) – bei einem GE-Messvergleich (Damm-Höhe im GE nachmessen) ggf. nachjustieren.
- **Grundterrain-Displacement [V Daten, H Maßstab]:** Jeder `<Layer>` hat `displacementMapId` (BC4 32²) und
  `displacementMaxHeight` (mapUS 0,25, Steinplatten/Sand 0,125, mudPebbles/gravelSmall 0). Werte: Asphalt, Gras, Sand
  exakt 0,5 (flach) → bestätigt 0,5 = neutral; Relief bei forestRockRoots (0,49–0,74), rock/rockForest, pebbles. Wir mischen
  die Layer im Vertex-Shader nach den Weight-Maps (2×2 Texel bilinear, wie die Textur) und legen den Feldboden mit seinem
  Anteil darüber. Gemeinsames Displacement-Array: Ebenen 0…85 Grund-Layer, dahinter die 37 Overlays.
- **Pflugschar (`customLayer`) [V Shader-Code]:** `readCustomLayer` mischt Farbe, Normale, Höhe und Porosität des
  Custom-Layers (mapUS: `plowShare` bei „plowed“, feiner glatt geschnittener Boden, Displacement-Map durchgehend 0) mit
  `customBlendFactor` = Custom-Flag der Laufzeit-Displacement-Karte (`sampleDisplacementCustomFlagUV`), die das Spiel
  hinter dem Pflug schreibt. Die gibt es in keiner Datei → im Editor Schalter „Pflugschar auf gepflügten Feldern“
  (Ansicht, Standard aus = wie der GE ohne Laufzeitdaten [H]). Das Displacement der Pflugschar wird nicht übernommen.
- **Schatten des Reliefs:** Selbstschatten per Raymarching im Fragment-Shader (`displacement_shadow`): vom Pixel 10 Schritte
  Richtung Sonne (bis min(1,5 m, 0,5 m / Steigung)), Höhe = Stride-1-Terrain + Displacement; ragt die Oberfläche über den
  Strahl → Schatten, kombiniert per min() mit den Sonnenschatten. Kostet bei mapUS/RTX 3070 kaum etwas (128 FPS am
  Damm-Feld). Ein Terrain-Shadow-Pass (feine Chunks in Kaskade 0/1) wurde verworfen: im Wald (x 424, z −31) verdunkelte er
  die Lichtflecken unter dem Blätterdach, bis der Caster ~2 m abgesenkt wurde; Akne, veraltete Shadow Map, Schürzen,
  Grund-Layer-Displacement und Kaskade 1 als Ursache ausgeschlossen, echte Ursache offen.
- **Geländeschatten [V GPU-Test Better GE]**. Für jede neu gezeichnete Sonnenkaskade werden die
  Patches aus Sicht der Sonne gewählt. Nur sonnenabgewandte Dreiecke des Höhenfelds schreiben Tiefe,
  ohne Schürzen und ohne feines Displacement. Der Test `offscreen_ridge_shades_the_valley_until_flattened`
  prüft Schattenwurf eines Grats außerhalb des Bildes, Wiederverwendung des Schattenbilds,
  Aus- und Einblenden sowie Einebnen. Der Vergleich im Wald auf mapUS und mit GE steht aus.
- Ferne [V Shader-Code]: `DistanceTexture` je (Typ, Winkel, Spray) wird in die LOD-Farbe eingebacken und mit
  Terrain-UV · 16 gekachelt, Winkel auf 0°/90° quantisiert (`quantizeRotation`). Auswahl bei mehreren Treffern [H]: Eintrag
  mit den meisten festen Feldern (1;*;1 → stubbleTillageFertilized vor *;*;1 → fertilizer). Wir blenden zwischen
  `lodBlendStart` und `lodBlendEnd` auf die DistanceTexture über (ohne Treffer: Mittelfarbe des Layers).
- Wasser (Kanal 10, nass) wird nicht dargestellt (Editor zeigt trockenes Wetter).
- mapUS-Basegame: densityMap_ground ist leer (alle 0) – Feldzustände setzt das Spiel zur Laufzeit aus `fields.xml`.
- Editor: Ground-Map (4096², R16Uint, 32 MB) wird im Hintergrund dekodiert; Field-Toolkit-Änderungen (und Undo/Redo)
  laden nur das geänderte Rechteck nach (`planes_changed`).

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

## Data Planes im Editor (`scene::planes`)
- `MapDocument::plane_defs()` liest InfoLayer/DetailLayer/FoliageMultiLayer (Name, fileId, Kanäle, `<Group>`/`<Option>`,
  FoliageTypes); Datei = `<File>`-Name mit `.gdm`/`.grle` statt `.png`.
- `load_plane` (lazy), `edit_plane(fileId, Rechteck, f)`: Rechteck vorher/nachher als Undo-Delta im selben Verlauf wie
  die i3d (`Entry.planes`), `ChangeSet.planes_changed` meldet die Texel-Rechtecke (Foliage-Zellen werden neu erzeugt).
- Speichern: alle geänderten Planes vor der i3d, Schreibschutz für **alle** Ziele vorher geprüft; GDM über
  `GdmChunkCache` (nur dirty Chunks neu kodiert, Rest byte-identisch), GRLE komplett.
- Polygon-Rasterung `terrain::raster::polygon_ge` **[V, GE-Test T8]**: Texel `i` deckt `[i, i+1)·size/N − size/2`;
  er wird gesetzt, wenn sein Quadrat – je Seite um `grow` Texel vergrößert – das Polygon **echt** schneidet (bloßes
  Berühren zählt nicht). **Info-Layer (GRLE): `grow` = ½**, **Density Maps (GDM): `grow` = 0**. Gemessen an GEs
  „Felder neu malen“ + „Felder in Ackerland verwandeln“ für alle 78 mapUS-Felder: farmlands (1024², 2 m) 1 von
  340 000 Pixeln anders, Boden (4096², 0,5 m) 6 von 5,1 Mio. (Rundungsgrenzfälle; Test
  `tests/fields.rs::repainting_ge_result_changes_nothing`). Die frühere Regel „Texelmitte im Polygon“ war zu klein
  (fieldT8: 616 statt 742 Farmland-Pixel) → GE-Validierung meldete Randpixel auf Farmland 255.
  Warum die GRLE-Regel größer ist, ist offen [H: Info-Layer intern vertex-ausgerichtet bzw. `NEAREST_EXPAND`].

## Cache-Dateien – offen
- `*.terrain.lod.type.cache` 8.388.620 B = 12 B Header + 2048²·2: `lodTypeMap` des terrainShader, Byte 0 =
  Layer-Index (= geditherte Weight-Index-Karte) [V], Byte 1 = LOD-Index (255 = keiner) [H]
- `*.terrain.nmap.cache` 8.388.608 B = 2048²·2 (Normal Map?) [H]
- `*.terrain.occluders.cache` – entschlüsselt, siehe unten
GE erzeugt alle drei beim Speichern [GE, T3]. Nach Änderung nur von densityMap_ground: `lod.type` ändert sich lokal
(97 von 2048 4k-Blöcken), `nmap` und `occluders` identisch → lod.type hängt am Detail-/Bodenlayer, nmap an der Heightmap [H].
Für unseren Editor: `lod.type` und `nmap` dürfen fehlen, das Spiel meldet dazu nichts. Ohne `occluders` meldet es
„Missing terrain occluder cache“ und steht nach „Virtual Texture initialized“ still: Ellerbach 166 s, Maps mit der Datei 0,3 s
[Spiel-Log, 30.12.2026]. Gegenprobe [V]: Ellerbach mit der Datei aus dem Konverter braucht an der Stelle 0,3 s.

### `*.terrain.occluders.cache` [V: 25 Dateien vollständig gelesen, mapUS byte-genau geschrieben]

Code: `crates/terrain/src/occluders.rs`. Alles little-endian, ohne Auffüllung.

1. Kopf: `u32` Version 3, `u32` Kacheln je Seite N (Kachel = `occPatchSize` − 1 Höhenwerte), `u32` `occNumLODs`.
2. Netze: `u32` Punktzahl, Punkte (x, y, z) `f32` in Weltkoordinaten, `u32` Indexzahl, Indizes `u16`. Bei
   `occNumLODs="0"` je Kachel zeilenweise: Gelände, Lückenfüller zur nächsten Zeile (z), zur nächsten Spalte (x), am Rand
   der Map ohne diese. Zusammen N² + 2·N·(N − 1). Mit einem LOD sind es bei N = 32 9984 Netze, Reihenfolge der Zusatznetze offen.
3. Zweiter Kopf: N, N, `occNumLODs` + 1.
4. Je Kachel und LOD der Rand: `u32` Punktzahl, Punkte (x, z, Höhe) ab der Ecke des Geländes, vier `u16`: Punkte an den
   Ecken (0, 0), (1, 0), (1, 1), (0, 1). Umlauf ab (0, 1) über (0, 0).

Im Basegame liegt das Netz unter dem Gelände (mapEU: 99,6 % der Proben, Median 1,25 m). Unseres liegt immer darunter:
Zellen von 16 Werten, jeder Punkt so tief wie die tiefste Stelle der Zellen um ihn (Ellerbach: Median 1,6 m).

## Bearbeiten und Speichern (Terrain-Pinsel, 2026-12-14)
Plan/Bedienung: `docs/plans/terrain-brushes.md`, Code: `crates/scene/src/terrain_edit.rs`, `crates/scene/src/brush.rs`.
- Heightmap: Ecken-Raster, Texel `px` bei `x = Ursprung − Größe/2 + px · unitsPerPixel` (wie beim Rendern), Höhe
  `v / 65535 · heightScale` + Ursprung y. Gespeichert als 16-bit-Grau-PNG (Pixel-Roundtrip per Test, GE-Abnahme T13 offen).
- Weight-Maps: Texelmitte bei `(wx + 0,5) · Größe/W`. „Hinzufügen“ setzt den Texel exklusiv (Gewicht 255) auf einen Layer,
  damit bleibt die Eigenschaft „genau ein Layer je Texel“ der Basegame-Maps erhalten [H: GE malt vermutlich ebenso
  gedithert, T13]. CombinedLayer: Variante 01/02 per Rauschflecken (~3 m), vgl. die 1–10-m-Flecken in mapUS [H].
- Speichern schreibt nur Weight-Maps von Layern, die im geänderten Bereich vorher oder nachher Gewicht hatten; außerhalb des
  geänderten Rechtecks bleibt das Original pixelgleich.
