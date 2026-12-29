# i3d-Layerdefinitionen ↔ GDM/GRLE (FS25)

Analyse: `research/foliage_xref.py` (mapUS). **[V]** = gegen Dateiinhalt geprüft, **[GE]** = im Editor bestätigt, **[H]** = Hypothese.

## Verknüpfung über File-IDs
`densityMapId` / `fileId` → `<File fileId=… filename=…>` in `<Files>`. In der i3d steht **`.png`**, auf der Platte liegt
`.gdm` (Density Maps) bzw. `.grle` (Info-Layer) mit gleichem Basisnamen. Engine/GE ersetzen die Endung [V für mapUS: alle 17].

## FoliageMultiLayer → GDM
Siehe [Die elf Fruchtkanäle](foliage-fruits.md) für alle 30 Typen, Lua-Lese- und Schreibpfade,
die Zuordnung der Zustände und den interaktiven Pixelrechner.

```xml
<FoliageMultiLayer densityMapId="640" numChannels="11" numTypeIndexChannels="6" compressionChannels="6">
  <FoliageType name="decoFoliage" foliageXmlId="582"/>   <!-- Typindex 1 -->
  …
  <FoliageType name="wheat" foliageXmlId="588"/>         <!-- Typindex 7 -->
```
| i3d-Attribut | GDM | Bedeutung |
|---|---|---|
| `numChannels` | Header numChannels | Bits pro Pixel insgesamt [V] |
| `numTypeIndexChannels` | Header-Byte 13 | untere Bits = Typindex [V] |
| `compressionChannels` | Header bounds (Kompressionsbereich-Grenze) | Speicher-Detail, i. d. R. = numTypeIndexChannels [V] |

Pixelwert = `typeIndex | (state << numTypeIndexChannels)` [V]
- **typeIndex** 0 = nichts, k = k-te `<FoliageType>` in Dokumentreihenfolge (1-basiert) [V: Pixelverteilung passt – meadow 4,4 Mio px,
  Früchte auf der Basismap praktisch leer]. ⇒ **Reihenfolge der FoliageTypes ist Teil des Datenformats** – Umsortieren / Einfügen
  in der Mitte verschiebt alle Indizes, die GDM müsste umgeschrieben werden. 6 Bit → max. 63 Typen.
- **state** = restliche Bits (hier 5). Aufbau kommt aus der Foliage-XML (`foliageXmlId` → z. B. `$data/foliage/wheat/wheat.xml`):
  `<foliageLayer densityMapChannelOffset numDensityMapChannels>` – Hauptlayer Offset 0, 4 Bit (Wachstumszustand);
  manche Früchte (Kartoffel, Rüben, Zuckerrohr, Reis, …) haben einen zweiten Layer Offset 4, 1 Bit (z. B. Kartoffelkraut „haulm“).
  Deshalb 11 = 6 + 4 + 1 Kanäle.
- **Pro Ebene gilt: Wert v = v-te `<foliageState>` (1-basiert, 0 = kein Eintrag)** [GE, T4: Weizen 8 = harvestReady,
  Sonnenblume 7 = greenBig2]. Die States sind frei definierbar: bei `decoFoliage` sind es keine Wachstumsstufen, sondern
  verschiedene Pflanzenarten (smallDenseMix, rumex, coneflower, …) – ein FoliageType kann so bis zu 15 Arten bündeln.
  [V] Auf mapUS ist der Hauptzustand `state & 15`, die Ablage `(state >> 4) & 1`. Bei 39 Wiesenpixeln
  liegt der Hauptzustand über den sechs definierten Werten. Die Wirkung ist offen [H].

Einzeltyp-Layer (`numTypeIndexChannels="0"`): Pixel = Zustand direkt (decoBush 4 Bit/2048², weed 4 Bit, stone 3 Bit) [V].

## DetailLayer (Boden) → GDM
Details zu `terrainDetail` und allen vier Gruppen in [Die elf Bodenkanäle](ground-detail.md).

- `terrainDetail` → densityMap_ground.gdm, 11 Kanäle. `<Group name firstChannel numChannels>` definiert Bitfelder:
  GroundType 0–3, GroundAngle 4–6, Spraytype 7–9, Water 10. `<Option value name>` = Werte (z. B. 2 = Cultivated) [GE, T3].
  `combinedValuesChannels="0 4 0;4 3 0;7 3 0;10 1 0"` = dieselben Felder (firstChannel numChannels ?) [H].
  `DistanceTexture match="GroundType;Angle;Spray"` = Fernansicht-Textur je Wertkombination [H].
- `terrainDetailHeight` → densityMap_height.gdm, 12 Kanäle: 0–5 Füllgut-Typindex (`combinedValuesChannels="0 6 0"`),
  6–11 Höhe (`heightFirstChannel=6 heightNumChannels=6 maxHeight=4`) [H], `compressionChannels=6` = GDM-Grenze [V].

## InfoLayer → GRLE
`<InfoLayer name fileId numChannels>` + `<Group firstChannel numChannels>`/`<Option>` wie oben; Pixel 8 Bit [V].

## Foliage-Layer verwalten (Fenster „Foliage Layers“)
Code: `crates/scene/src/foliage_edit.rs`, UI `crates/app/src/panels/foliage_layers.rs`, GE-Test T19.
- **Limit:** höchstens `2^numTypeIndexChannels − 1` Typen (mapUS-Früchte 6 → 63, davon 30 belegt); Einzeltyp-Layer
  (`0`) genau 1. Zustandskanäle = `numChannels − numTypeIndexChannels`, ein Typ braucht max(`densityMapChannelOffset +
  numDensityMapChannels`) seiner Foliage-XML (Basegame: 4, Früchte mit Kraut 5, Steine 3). Zusammen ≤ 16 [H GE].
- **Hinzufügen** hängt den Typ an (Index = Anzahl + 1), die GDM bleibt unverändert. **Neue Density Map:** eigener
  `<FoliageMultiLayer>`, leere GDM (Header wie Basegame: Einzeltyp 1 Bereich, sonst Grenze bei den Typ-Kanälen) [GE, T19a: decoBushEU malbar].
- **Limit erhöhen / Kanäle umbauen:** GDM wird Pixel für Pixel umgerechnet (`typ | zustand << neueTypKanäle`),
  `numChannels`, `numTypeIndexChannels`, `compressionChannels` angepasst [GE, T19b: 6 → 7 Typ-Kanäle, Weizen/Zwiebel ok].
- **Typ löschen:** Pixel des Typs → 0, spätere Indizes −1; letzter Typ löscht den ganzen Layer, die GDM-Datei beim
  Speichern an derselben Stelle.

- **Icons** (`crates/app/src/foliage_icons.rs`): Zustand `harvestReady` (sonst erster sichtbarer), LOD mit Variante
  `BILLBOARD*` (sonst letzte), genau der UV-Bereich ihres Meshes; Alpha aus `alphaMap` R bzw. `mMaskMap` R+G. Foliage-
  Billboards mit `SEASONAL` haben *keinen* 2×2-Jahreszeiten-Atlas (Diffuse so groß wie die Maske oder nur ein Farbfleck,
  decoBushEU: Diffuse 32², Maske 1024×128) [V]. Zwiebel harvestReady ist ein flaches Quad (umgeknicktes Laub, Draufsicht).

## FoliageSystem [V mapUS]
`<FoliageSystem cellSize="8" graphicsCellScale="2" …>` unter `<Layers>` des Terrains; Code `scene::FoliageSystem`
(`MapDocument::foliage_system`). mapUS: 4 Multi-Layer – groundFoliage (2048², 4 Bit, decoBush), fruits (4096², 11 Bit,
30 Typen), weed (4096², 4 Bit), stones (4096², 3 Bit). Belegung (Pixel): Wiese 4,45 Mio. (fast nur Zustand 4 =
harvestReady), decoFoliage 1,26 Mio. (alle 15 Zustände), Sonnenblume 27.510 (nur Zustand 7, Feld x 488…573,
z −702…−548, Labyrinth), Weizen nur 18 Pixel. Shader des Typs: `fruitGrowthFoliageShader` (48 i3ds),
`solidFoliageShader` (11: Steine, Kraut, Waldboden, Wasserpflanzen), `windShader` (3).

## Foliage-XML (`$data/foliage/<name>/<name>.xml`) [V Sweep: 45 XMLs, 433 Zustände, 830 Shapes, 1.653 LODs]
Code: `assets::foliage_xml` (Parser), Tests `cargo test -p assets --test foliage` (mapUS-Typen; Sweep `-- --ignored`).
```xml
<foliageType>
  <fruitType …/> <growth …/>                       <!-- Gameplay, für die Darstellung unerheblich -->
  <foliageLayer densityMapChannelOffset="0" numDensityMapChannels="4" numBlocksPerUnit="1.8" shapeSource="wheat.i3d">
    <foliageStateDefaults width="1" height="1" widthVariance="0.2" heightVariance="0.2" horizontalPositionVariance="0.5"/>
    <foliageLodDefaults lod="0" viewDistance="18" blendOutDistance="2" atlasSize="1" atlasOffset="1 0" texCoords="0 0 1 1"/>
    <foliageLodDefaults lod="1" viewDistance="80" blendOutDistance="2" …/>
    <foliageState name="invisible"/>                          <!-- Wert 1: ohne Shape = unsichtbar -->
    <foliageState name="greenSmall" numBlocksPerUnit="3.2">   <!-- Wert 2 -->
      <foliageShape probability="120">                       <!-- Variante, Gewicht (fehlt = 1) -->
        <foliageLod blockShape="0>0|0"/>                      <!-- LOD 0 -->
        <foliageLod blockShape="0>1|0" viewDistance="60"/>    <!-- LOD 1, optional eigene Sichtweite -->
```
- **`blockShape` = GIANTS-Indexpfad** in der `shapeSource`-i3d (relativ zur XML): erste Zahl = Wurzelknoten der
  Szene, danach `|`-getrennte Kindindizes [V: alle 1.653 Pfade des Basegames zeigen auf `<Shape>`]. Shapes liegen
  ohne Knotentransformation im Ursprung (kleine Offsets in den i3ds werden ignoriert [H]).
- Pro Zustand mehrere `foliageShape` = zufällige Varianten nach `probability` (meadowUS harvestReady: Gras 180,
  8 Blumen à 0,1). Ein `foliageShape` hat i. d. R. 2 LODs: LOD0 = 3D-Büschel (20–230 Dreiecke, ~1 m breit, Fuß bis
  0,3 m unter 0 versenkt), LOD1 = ein Quad (Material-Variante `BILLBOARD*`).
- **Blockdichte** [H, plausibel]: Blöcke auf einem Raster mit Abstand `1/numBlocksPerUnit` m je Achse (Zustand
  überschreibt Ebene); Reihenkulturen statt dessen `plantSeparation="x z"` (Kartoffel 0,75/0,65 m = realer
  Reihenabstand → stützt „pro Meter“). `plantLayoutRotation`, `alignsToSun`, `distanceMap*` nicht ausgewertet.
- Zweite `foliageLayer` (`name="haulm"`, Offset 4, 1 Bit, eigene shapeSource) = Kraut von Kartoffel/Rüben usw.
- Basegame-Fehler: `forestPlants/mediumGroundPlants.xml` und `meadowUS/meadowUSHigh.xml` verweisen auf fehlende i3ds
  (von mapUS nicht genutzt).

## fruitGrowthFoliageShader [V Code der XML, H Engine-Teil]
- `SOFTWARE_INSTANCING`: Engine liefert je Instanz `blockPosition`, `rotAngle`, `widthHeightScale` (aus
  `sizeAndSizeVariance` = width/height/Varianzen), `atlasIndex`; Formel der Varianz liegt in der Engine [H: Editor
  nimmt `size · (1 + var · (r − ½))`].
- Vertex: `pos *= (w, h, w)`, Drehung um Y (`rotAngle·π`; Variante `PLANT_ROTATION`: `lerp(−x, x, rand) + y` aus
  `plantRotate`, Default 0,4363/1,57 → Sonnenblumen schauen alle in eine Richtung), + Blockposition.
- `BILLBOARD_180`: Quad dreht um Y zur Kamera (`side = normalize(cross(camToPos, up))`); Atlas mit **8 Ansichten
  nebeneinander** (Quad-UV deckt 1/8 der Breite [V: alle LOD1-Quads u ∈ 0…0,125; jede Kachel enthält die Pflanze,
  Test `map_us_foliage_alpha_masks`]); Kachel = `floor(4·Blickwinkel/π)` (Vorzeichen per Kreuzprodukt), Überblendung
  mit der nächsten Kachel (`saturate(2·frac − 0,5)`).
- Alpha: ohne `SEASONAL` `alphaMap.x` (BC4), mit `SEASONAL` `mMaskMap` R+G + Jahreszeiten-Atlas wie Baumlaub;
  ausgeschnitten wird immer (`alphaForceMode="use"`, Schwelle 0,5 [H]). Orientierung wie alle Texturen (V nach oben):
  Anteil deckender Maske über die Dreiecksflächen – meadowUS 48 % (gespiegelt 24 %, Maske gesamt 21 %), Sonnenblume 66 %
  (47 %/37 %), decoBush 44 % (8 %/17 %).
- `DISTANCE_BLENDING`: `fadeInOutStartEnd` aus `viewDistance`/`blendOutDistance`, Distanz **xz** zur Kamera
  (`lodViewpointToBlockDistance`). Licht: Rückseite `translucencyAmount` (Default 0).

## Darstellung im Editor
Code: `render::foliage` (CPU: Zellen, Generierung, Sichtbarkeit), `render::foliage_gpu` + `shaders/foliage.wgsl`,
`app::foliage` (Laden), Menü Ansicht → Foliage (an/aus, Sichtweiten-Faktor), Overlay/Statusleiste „Foliage“.
- **Laden** (Hintergrund): GDMs dekodieren (u16), XMLs parsen, Indexpfade → shapeIds; Shape-Dateien über die
  `RefLibrary` (Geometrie-Arena, Materialien/Texturen wie ReferenceNodes). mapUS: 33 Typen, 429 Varianten, 43 Dateien,
  ~170–380 ms.
- **Generierung auf der CPU** (statt GPU-Compute): pro Zelle (cellSize·graphicsCellScale = 16 m) ~0,15 ms, Ergebnis
  wiederverwendet, deterministisch testbar, keine GPU-Rückläufe/Indirect-Zähler je Mesh nötig; GPU bekommt nur neue
  Zellen (Slot-Allocator, 32 B/Instanz). Zellen im Umkreis `max viewDistance · Faktor`, nächste zuerst, Budget
  4 ms/Frame. Raster welt-fest, Jitter/Drehung/Größe/Variante aus Hash(Layer, Typ, Zustand, Rasterindex) → kein
  Flackern. Block entsteht, wenn der Texel an der gejitterten Position den Typ/Zustand trägt; Texel `i` deckt
  `[i, i+1)·size/N` [H, visuell: Sonnenblumen exakt im eingezäunten Feld].
- Höhe = gerenderte Terrainoberfläche bei Stride 1 (im Foliage-Umkreis zeichnet das Terrain-LOD Stride 1).
- Sichtbarkeit je Frame bei Kamerabewegung: Zellen gegen Frustum, je Instanz LOD nach xz-Distanz, im Ausblendbereich
  in beiden LODs; Shader blendet per Dithering über (gleiches Muster, komplementär).
- Tests: `render::foliage::tests` (Determinismus, Dichte, Höhe, Zellen-Inkrement, LOD-Wahl), `app::foliage::tests`
  (GDM-Wert → Typ/Zustand → Shape, Alpha-Masken; Flug über mapUS `-- --ignored`: Zellen max 4,2 ms, Sichtbarkeit
  max 0,9 ms pro Frame, Höhe = Terrain, Sonnenblumen 1,95/m² bei Soll 1,93).
- FPS (Release, VSync aus, DX12, 2018×1235, aus → an): Wiese nah 408 → 174 (51k gezeichnete Instanzen),
  Sonnenblumenfeld 391 → 351, Übersicht 423 → 422, Start `persp` 327 → 290.
- Offen: Fernansicht über `distanceMap` (Terrain-Fernfarbe je Zustand), Wind/Biegung, Jahreszeiten, Varianz-Formel
  der Engine, `PLANT_ROWS`/`PLANT_FIELD_ROTATION` (Reihen nach Feldrichtung aus densityMap_ground), Hauptlayer-Zustände
  > Anzahl definierter States (meadow: unsichtbar [H]), Schatten.
