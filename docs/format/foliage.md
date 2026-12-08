# i3d-Layerdefinitionen ↔ GDM/GRLE (FS25)

Analyse: `research/foliage_xref.py` (mapUS). **[V]** = gegen Dateiinhalt geprüft, **[GE]** = im Editor bestätigt, **[H]** = Hypothese.

## Verknüpfung über File-IDs
`densityMapId` / `fileId` → `<File fileId=… filename=…>` in `<Files>`. In der i3d steht **`.png`**, auf der Platte liegt
`.gdm` (Density Maps) bzw. `.grle` (Info-Layer) mit gleichem Basisnamen. Engine/GE ersetzen die Endung [V für mapUS: alle 17].

## FoliageMultiLayer → GDM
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
- **Zustandswert v = v-te `<foliageState>` der Pflanzen-XML (1-basiert, 0 = leer)** [GE, T4: Weizen 8 = harvestReady,
  Sonnenblume 7 = greenBig2]. Die States sind frei definierbar: bei `decoFoliage` sind es keine Wachstumsstufen, sondern
  verschiedene Pflanzenarten (smallDenseMix, rumex, coneflower, …) – ein FoliageType kann so bis zu 15 Arten bündeln.
  Offen: meadow nutzt auf der Map Werte > Anzahl definierter States (6) – vermutlich unsichtbar/Altlast.

Einzeltyp-Layer (`numTypeIndexChannels="0"`): Pixel = Zustand direkt (decoBush 4 Bit/2048², weed 4 Bit, stone 3 Bit) [V].

## DetailLayer (Boden) → GDM
- `terrainDetail` → densityMap_ground.gdm, 11 Kanäle. `<Group name firstChannel numChannels>` definiert Bitfelder:
  GroundType 0–3, GroundAngle 4–6, Spraytype 7–9, Water 10. `<Option value name>` = Werte (z. B. 2 = Cultivated) [GE, T3].
  `combinedValuesChannels="0 4 0;4 3 0;7 3 0;10 1 0"` = dieselben Felder (firstChannel numChannels ?) [H].
  `DistanceTexture match="GroundType;Angle;Spray"` = Fernansicht-Textur je Wertkombination [H].
- `terrainDetailHeight` → densityMap_height.gdm, 12 Kanäle: 0–5 Füllgut-Typindex (`combinedValuesChannels="0 6 0"`),
  6–11 Höhe (`heightFirstChannel=6 heightNumChannels=6 maxHeight=4`) [H], `compressionChannels=6` = GDM-Grenze [V].

## InfoLayer → GRLE
`<InfoLayer name fileId numChannels>` + `<Group firstChannel numChannels>`/`<Option>` wie oben; Pixel 8 Bit [V].
