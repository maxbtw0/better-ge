# LS25 · terrainDetail und die elf Bodenkanäle

**Beispiel Gegrubbert** · Ein Pixel mit dem Wert 2 ist `Cultivated` bei Winkel 0, ohne Auftrag
und mit ausgeschaltetem Wasserbit. Auch 66 ist `Cultivated`, diesmal mit um 90° gedrehter
Textur. Für die Abfrage „Ist der Boden gegrubbert?“ gilt also `(pixel & 15) == 2`.

[V] Dateiinhalte und Rechnung, für GDM mit byteidentischem Roundtrip. [Lua] Befund aus den
lokalen dekompilierten Skripten in `LS25_scripts_decompiled/`. [Shader] Quelltext der
installierten `$data/shaders/terrainShader.xml`. [GE] bestehendes Testprotokoll in
[ge-tests.md](../ge-tests.md). [H] noch ungeklärte Engine-Semantik.

## Bitaufteilung [V, Lua]

`mapUS.i3d:9514–9578` definiert die vier Gruppen. Die logischen Kanäle sind ab 0 nummeriert.
Der GDM-Decoder liefert den entpackten Wert. Die Bits einer Gruppe ergeben gemeinsam eine Zahl.

```text
Kanal     10  | 9  8  7 | 6  5  4 | 3  2  1  0
Feld       W  | Auftrag | Winkel  | Bodentyp
Maske   0x400 |   0x380 |   0x070 |    0x00F
```

| Kanal | Beitrag zum Pixel | Beitrag zum Feld |
|---:|---:|---|
| 0 | 1 | GroundType +1 |
| 1 | 2 | GroundType +2 |
| 2 | 4 | GroundType +4 |
| 3 | 8 | GroundType +8 |
| 4 | 16 | GroundAngle +1, also 22,5° |
| 5 | 32 | GroundAngle +2, also 45° |
| 6 | 64 | GroundAngle +4, also 90° |
| 7 | 128 | Spraytype +1 |
| 8 | 256 | Spraytype +2 |
| 9 | 512 | Spraytype +4 |
| 10 | 1024 | Water, Nässemarkierung |

```text
B = pixel & 15
A = (pixel >> 4) & 7
S = (pixel >> 7) & 7
W = (pixel >> 10) & 1
pixel = B + 16 * A + 128 * S + 1024 * W
```

Beispiel `164 = 4 + 16 × 2 + 128 × 1` ergibt gepflügt, 45°, Dünger, Wasser aus.
Wer nur den Bodentyp auf gegrubbert ändern will, schreibt `(pixel & ~15) | 2`.
Das Ergebnis 162 erhält die Richtung und den Auftrag. Ein Werkzeug im Spiel kann je nach
Arbeitsgang weitere Ebenen ändern. Die Formel verändert gezielt nur das Bodenfeld.

## Der XML-Abschnitt [V]

```xml
<DetailLayer name="terrainDetail" densityMapId="614" numDensityMapChannels="11"
             compressionChannels="11" cellSize="8" objectMask="0xff00ff" decalLayer="1"
             viewDistance="75" blendOutDistance="5" densityMapShaderNames="terrainDetailMap"
             combinedValuesChannels="0 4 0;4 3 0;7 3 0;10 1 0"
             channelOverlayTypes="groundDetail;;spray">
```

| Attribut | Bedeutung und Sicherheit |
|---|---|
| `name="terrainDetail"` | Feldboden des Terrains. Der folgende `terrainDetailHeight` ist die separate Schüttgutkarte mit eigener Höhe. |
| `densityMapId="614"` | Lokale `File`-Referenz auf `$data/maps/mapUS/data/densityMap_ground.png`. Physische Datei `densityMap_ground.gdm`. Bei mapEU steht 334, bei mapAS 681. |
| `numDensityMapChannels="11"` | 11 logische Bits, also 0–2047 pro Pixel. Im GDM-Header steht an Byte 11 die Kanalzahl 11, an Byte 13 die Typindexbreite 0. Die vier Bodenbits liegen innerhalb der normalen Daten. |
| `compressionChannels="11"` | Alle elf Bits liegen zusammen in einem Kompressionsbereich je 32 × 32 Pixel. Header-Byte 12 ist 1, keine inneren Bereichsgrenzen. Die vier Gruppen sind unabhängig davon lesbar. |
| `cellSize="8"` | Größe der Detailzelle. [H] Die genaue interne Verwendung zum Aufteilen und Ausblenden ist offen. Der Pixelabstand folgt separat aus 2048 m / 4096 = 0,5 m. |
| `objectMask="0xff00ff"` | Objektmaske 0x00FF00FF = 16.711.935, identisch zur dezimalen Angabe am FoliageSystem. [H] Die einzelnen Render- und Filterbits sind in den untersuchten Lua-Pfaden nicht aufgelöst. |
| `decalLayer="1"` | Zuordnung zur Decal-Ebene 1. Foliage hat 0, Schüttgut 2. [H] Die genaue Auswertung der Ebenen in der Engine bleibt offen. |
| `viewDistance="75"`, `blendOutDistance="5"` | Sichtweite des Nahdetails und Länge des Übergangs in Metern. [H] Die genaue Kurve und Einflüsse der Grafikeinstellungen sind nicht durch diesen XML-Wert allein festgelegt. |
| `densityMapShaderNames="terrainDetailMap"` | Name der Shader-Textur. `terrainShader.xml:49,326,412–420` liest die Daten als Integer und zerlegt sie in Boden, Drehung, Auftrag und Nässe. |
| `combinedValuesChannels` | Vier Tripel. Die ersten beiden Zahlen entsprechen jeweils Startbit und Breite. Die letzte Zahl ist hier immer 0. [H] Ihre Bedeutung bei anderen Werten ist offen. |
| `channelOverlayTypes="groundDetail;;spray"` | Die erste Gruppe verwendet `groundDetail`, die zweite hat einen leeren Platz für die Drehung, die dritte verwendet `spray`. Wasser wird als Materialparameter ausgewertet. [V, Shader, GE T9] |

Unterhalb des Layers gibt `Group#name` die Gruppe an, `firstChannel` den Start und
`numChannels` die Breite. `Option#value` ist die lokale Zahl **vor** der Verschiebung.
`Option#name` ist der Anzeigetext. Die Lua-Zuordnung kommt aus einer eigenen Datei.

## Was das Spiel tatsächlich lädt [V, Lua]

1. `field/FieldGroundSystem.lua:31–105` liest zuerst `$data/maps/maps_fieldGround.xml`,
   danach die in `mapUS.xml:26` angegebene `$data/maps/mapUS/config/fieldGround.xml`.
   Der Standard definiert `groundTypes`, `groundAngle`, `sprayTypes` und `water` jeweils mit
   `useDefaultTerrainDetail="true"`. Die mapUS-Datei ergänzt sechs separate Info-Layer.
2. `FieldGroundSystem.lua:118–125,184–216` bindet die vier Bereiche an dieselbe Terrain-ID und
   merkt sich Start, Breite und Maximalwert. `getValueAtWorldPos` liest die Dichte und isoliert
   das gewünschte Feld per Schieben und Maskieren (Zeilen 437–449).
3. `field/FieldUpdateTask.lua:373–406` schreibt Typ, Richtung, Auftragsart, Wasser und
   Zusatzwerte getrennt. `field/FieldState.lua:110–122` liest unter anderem den Bodentyp,
   die Auftragsart und den Düngegrad separat. Auch der
   [offizielle FieldManager](https://gdn.giants-software.com/documentation_scripting_fs25.php?category=17&class=183&version=script)
   ermittelt Auftragswerte und die Maxima der Stufen getrennt.

### GroundType · alle 16 Werte [V, Lua, GE T3/T9]

| B | Bits 3–0 | i3d-Option | Bedeutung | FieldGroundType (Lua-ID) |
|---:|---|---|---|---|
| 0 | 0000 | keine Option | kein Feldboden-Overlay | NONE (1) |
| 1 | 0001 | Stubble Tillage | Stoppelbearbeitung | STUBBLE_TILLAGE (2) |
| 2 | 0010 | Cultivated | gegrubbert | CULTIVATED (3) |
| 3 | 0011 | Seedbed | Saatbett | SEEDBED (4) |
| 4 | 0100 | Plowed | gepflügt | PLOWED (5) |
| 5 | 0101 | RolledSeedbed | gewalztes Saatbett | ROLLED_SEEDBED (6) |
| 6 | 0110 | Ridge | Dämme | RIDGE (7) |
| 7 | 0111 | Sown | gesät | SOWN (8) |
| 8 | 1000 | Direct Sown | Direktsaat | DIRECT_SOWN (9) |
| 9 | 1001 | Planted | gepflanzt | PLANTED (10) |
| 10 | 1010 | Ridge (Sown) | besäte Dämme | RIDGE_SOWN (11) |
| 11 | 1011 | Rollerlines | Walzenspuren | ROLLER_LINES (12) |
| 12 | 1100 | Harvest-Ready | erntereifer Feldboden | HARVEST_READY (13) |
| 13 | 1101 | Harvest-Ready Other | weitere erntereife Kulturen | HARVEST_READY_OTHER (14) |
| 14 | 1110 | Grass | Gras auf Feldboden | GRASS (15) |
| 15 | 1111 | Grass (Cut) | gemähtes Gras | GRASS_CUT (16) |

**Wichtig für Werkzeuge** · `FieldGroundType.CULTIVATED` hat in `field/FieldGroundType.lua`
die Lua-ID 3. `getValueByType` schlägt sie in der XML-Zuordnung nach und liefert **2**.
Die 3 direkt zu schreiben würde ein Saatbett erzeugen. Das Muster „Lua-ID minus eins“ passt
bei den Standardböden, für modifizierte Zuordnungen ist der Lookup maßgeblich.

Die Standard-XML definiert `sowable` als 1–6 und `sowing` als 7–10. Diese Intervalle werden
in `FieldGroundSystem.lua:90–93,394–399` geladen. Die konkreten Geräte setzen zusätzliche Filter.
Beispiele aus `utils/FSDensityMapUtil.lua`:

- `updateCultivatorArea` (702–763) holt den Wert für `CULTIVATED`, setzt ihn durch Feld-
  und Fruchtfilter und schreibt separat die Arbeitsrichtung auf gegrubbertem Boden.
  Es ruft auch `removeSprayArea` auf und kann Steine und Unkraut aktualisieren.
- `updateDiscHarrowArea` (765–909) unterscheidet Saatbett und Stoppelbearbeitung.
  `updatePlowArea` (988–1060) verwendet `PLOWED`. `updateRollerArea` (250–327)
  unterscheidet gewalztes Saatbett und Walzenspuren.
- `updateSowingArea` und `updateDirectSowingArea` (2055–2382) verarbeiten Boden und
  Pflanzenzustand getrennt. Ein gemaltes `Sown` erzeugt allein keine Frucht.
  `Grass` und `Grass (Cut)` sind ebenfalls Bodenbilder. Die Pflanzen selbst stehen
  in [densityMap_fruits](foliage-fruits.md).

### GroundAngle · alle acht Richtungen [V, Lua, Shader]

| A | Bits 6–4 | Pixelanteil | i3d-Beschriftung | Spieldialog / UV |
|---:|---|---:|---|---:|
| 0 | 000 | 0 | fehlt | 0° |
| 1 | 001 | 16 | −22,5° | 22,5° |
| 2 | 010 | 32 | −45° | 45° |
| 3 | 011 | 48 | −67,5° | 67,5° |
| 4 | 100 | 64 | −90° | 90° |
| 5 | 101 | 80 | −112,5° | 112,5° |
| 6 | 110 | 96 | −135° | 135° |
| 7 | 111 | 112 | **−177,5°** | **157,5°** |

Bearbeitungsrichtungen wiederholen sich nach 180°. `FieldGroundSystem.lua:58–60` und
`gui/dialogs/FieldStateDialog.lua:61–68` rechnen mit π / 8. `vehicles/specializations/Cultivator.lua:270`
übergibt einen aus der Fahrtrichtung ermittelten Winkel an `FSDensityMapUtil.convertToDensityMapAngle`
(3108–3117). Das entspricht für Eingaben im Bogenmaß:

```text
A = floor(Winkel / π * 8 + 0.5) modulo 8
```

Beispiele: 180° → 0, −22,5° → 7, −177,5° → 0. `terrainShader.xml:434–445` dreht die
Texturkoordinaten um A × 22,5° und die Normale gegenläufig. Eine Drehung der UVs wirkt auf
das abgetastete Muster invers. Die Größenabweichung bei Option 7 bleibt auch nach dem
Vorzeichenwechsel bestehen. [H] Sehr wahrscheinlich ein Beschriftungsfehler der i3d.
Bei einer Erweiterung der Winkelbreite müssen auch die nachfolgenden Felder verschoben,
bestehende Winkel neu quantisiert und die XML-Definitionen synchron geändert werden.

### Spraytype · Auftrag und Arbeitsmaske [V, Lua, Shader]

| S | Bits 9–7 | Pixelanteil | i3d-Option | Bedeutung / Lua-Zuordnung |
|---:|---|---:|---|---|
| 0 | 000 | 0 | fehlt | kein Auftrag, FieldSprayType.NONE (1) |
| 1 | 001 | 128 | Fertilizer | Dünger, FERTILIZER (2) |
| 2 | 010 | 256 | Manure | Mist, MANURE (4) |
| 3 | 011 | 384 | Liquidmanure | Gülle, LIQUID_MANURE (5) |
| 4 | 100 | 512 | Lime | Kalk, LIME (3), bei aktivem Kalksystem |
| 5 | 101 | 640 | Straw Chopper | Strohhäcksel, FieldChopperType.CHOPPER_STRAW (1) |
| 6 | 110 | 768 | Maize Chopper | Maishäcksel, FieldChopperType.CHOPPER_MAIZE (2) |
| 7 | 111 | 896 | fehlt | reservierte temporäre Arbeitsmaske |

**Warum Wert 7 frei aussehen kann.** `FieldGroundSystem.lua:243–301` weist den höchsten
Wert für reguläre Spray- und Häckseldefinitionen ausdrücklich ab. Bei drei Bits ist das 7.
`FSDensityMapUtil.updateFertilizerArea` (1369–1424) markiert Kandidaten mit 7, entfernt
ungeeignete Pixel, erhöht mit dieser Maske die separate Düngestufe und ersetzt 7 durch
die tatsächliche Auftragsart. `updateGrassRollerArea` (328–436) verwendet dieselbe Technik.
Ein Editor sollte 7 als Rohwert anzeigen und nicht als siebten normalen Belag anbieten.

Die ID-Tabellen stehen in `field/FieldSprayType.lua` und `field/FieldChopperType.lua`.
`FieldGroundSystem.lua:350–373,406–408` trennt beide. Die Rückübersetzung über
`getFieldSprayTypeByValue` allein liefert bei Häckselwerten `NONE`. Deshalb für eine
vollständige Anzeige das rohe Dreierfeld auslesen. `terrainShader.xml:530–568,1295` mischt
die Auftragsfarbe über das Alpha der Textur. Bei Gülle berücksichtigt er auf dem PC die
Höhe und verändert die Rauheit. 5 und 6 behandelt der Parallax-Pfad als flach.

### Water · Kanal 10 [V, Lua, Shader]

0 bedeutet Nässemarkierung aus, 1 bedeutet `Watered`. Der konkrete Schreibpfad steht in
`placeables/specializations/PlaceableRiceField.lua:1194–1216`. Sobald die Sichtbarkeit
des Wassers wechselt, setzt der Server im Feldpolygon über `FieldUpdateTask` den Wert
auf 1 für `field.waterHeight > 0`, sonst auf 0. `terrainShader.xml:551–558,701` passt
bei 1 Farbe, Rauheit und Porosität des Feldbodens an. Regen wirkt über weitere Shaderparameter.

Die Wasserhöhe und Liter pro Quadratmeter werden separat behandelt.
`field/RiceFieldUpdateTask.lua:21–37` vergleicht die Wassermenge mit den Anforderungen
der jeweiligen Fruchtstufe. Aus Bit 10 lässt sich weder die Füllhöhe noch die Feldart
ableiten. Der Schalter allein erzeugt keine Wasserfläche.

### Was außerhalb dieser elf Bits liegt [V, Lua]

`$data/maps/mapUS/config/fieldGround.xml` definiert folgende getrennte Info-Layer
mit Startkanal 0. Ihre Werte kann eine Feldoperation gleichzeitig mit dem Boden aktualisieren.

| Info-Layer | Breite | Bedeutung |
|---|---:|---|
| `infoLayer_sprayLevel` | 2 | Düngestufe, auf mapUS per `maxValue="2"` begrenzt |
| `infoLayer_limeLevel` | 2 | Kalkstufe |
| `infoLayer_plowLevel` | 1 | Pflugstatus |
| `infoLayer_stubbleShredLevel` | 1 | Stoppelzerkleinerung / Mulchstatus |
| `infoLayer_rollerLevel` | 1 | Walzstatus |
| `infoLayer_fieldType` | 1 | 0 Standard, 1 Reisfeld |

Ein Boden mit `Lime` zeigt also einen Kalkauftrag. Die verbleibende Kalkstufe steht in
`limeLevel`. Dasselbe gilt für Walzenspuren und Walzstatus oder Pflugbild und Pflugstatus.
`mapUS.xml:105 ff.` ordnet unter `groundTypeMappings` dagegen Grundtexturen wie Asphalt
oder Kies zu. Diese Namen gehören zum Terrain-Anstrich.

## Texturen und Sonderfälle der Fernansicht

[V, GE T9] Die 15 `CombinedOverlayLayer` vom Typ `groundDetail` folgen den Bodenwerten
1–15. `Cultivated` zieht beispielsweise die Kombination `cultivated01;cultivated02` heran.
`plowed` hat zusätzlich `customLayer="plowShare"`. Die sechs `spray`-Overlays folgen S = 1–6.
Für die Wahl zwischen Variante 01 und 02 gibt es kein eigenes Bit in diesen elf Kanälen.

[V] `mapUS.i3d:9552–9577` enthält 26 `DistanceTexture`-Einträge. `fileId` verweist in
`<Files>` auf `$data/maps/textures/terrain/ground/distance/<Name>_distance_diffuse.png`.
[H] Folgende Lesart verwendet `match` in der Reihenfolge `B;A;S` und `*` als Platzhalter.
Der zweite Platz ist überall `*`. Ein vierter Platz für Wasser fehlt.

| Muster bzw. Bodenwerte | fileId → Name in derselben Reihenfolge |
|---|---|
| `1;*;0` | 615 → stubbleTillage |
| B = 2–6, 9 oder 10 bei S = 0 | 616 → cultivated |
| B = 7, 8 bei S = 0 | 617 → sown, 618 → directSown |
| B = 11, 12, 13, 14 bei S = 0 | 619 → harvestReady, 620 → harvestReadyOther, 621 → grass, 622 → grassCut |
| `*;*;1` bis `*;*;6` | 623–628 → fertilizer, manure, liquidManure, lime, straw, maizeChopper |
| B = 1, 7 bei S = 1 | 629 → stubbleTillageFertilized, 630 → directSownFertilized |
| B = 11, 12, 13, 14 bei S = 1 | 631–634 → harvestReadyFertilized, harvestReadyOtherFertilized, grassFertilized, grassCutFertilized |

**Auffälligkeit** · Ab 11 passen die Dateinamen bei S = 0 zum jeweils folgenden Bodentyp.
Für 15 fehlt eine eigene Regel ohne Auftrag. Auch `7;*;1` verweist auf `directSownFertilized`.
Bei `7;*;1` und `*;*;1` können zwei Muster gleichzeitig passen. [H] Ob die Engine priorisiert,
intern umnummeriert oder auf eine Ersatztextur zurückgreift, ist offen. Der Rechner zeigt
alle passenden XML-Zeilen. Die Nahwerte bleiben davon unabhängig.

## Messungen, Tests und Grenzen

[V] `densityMap_ground.gdm` der drei installierten Basiskarten jeweils vollständig dekodiert,
wieder kodiert und byteidentisch verglichen. Alle drei haben dieselbe Gruppenbelegung und
dieselben Optionsnamen. Die Häufigkeiten beziehen sich auf die **unveränderten Ausgangsdateien**.

| Rohwert | Bedeutung | mapUS | mapEU | mapAS |
|---:|---|---:|---:|---:|
| 0 | alle Bits 0 | 16.777.216 | 13.477.014 | 16.777.216 |
| 2 | Cultivated, 0° | 0 | 3.221.135 | 0 |
| 11 | Rollerlines, 0° | 0 | 40.039 | 0 |
| 40 | Direct Sown, 45° | 0 | 180 | 0 |
| 41 | Planted, 45° | 0 | 1 | 0 |
| 66 | Cultivated, 90° | 0 | 38.439 | 0 |
| 72 | Direct Sown, 90° | 0 | 408 | 0 |

[Lua, V] **Warum mapUS trotzdem Felder hat.** Bei einem neuen Spiel liest der Server in
`field/FieldManager.lua:121–207` die Vorgaben aus `mapUS.xml:28` bzw.
`$data/maps/mapUS/config/fields.xml`. `FieldUpdateTask` setzt Feldzustände für die
vordefinierten Flächen. Feld 4 startet beispielsweise mit `PLOWED`, ohne Frucht.
Feld 2 und 3 haben beide Boden `HARVEST_READY`, obwohl auf Feld 2 die Gerste schon abgeerntet
und auf Feld 3 der Weizen noch reif ist. Für geeignete Missionsfelder ohne Besitzer und ohne
Vorgabe erstellt der Manager weitere Startzustände. Eine reine Ansicht der GDM im Editor
kann daher von einer laufenden Partie abweichen.

[GE, V] Die bereits protokollierten Karten T3 und T9 wurden erneut byteidentisch durch den
GDM-Codec geschickt. T3 zeigt das gegrubberte Quadrat, T9 enthält 151 Rohwerte einschließlich
0, alle 15 Bodentypen, Winkel 0/2/4/6 und die sechs sichtbaren Aufträge. Zusätzlich wurde
eine rein im Speicher erzeugte GDM mit allen 2048 Kombinationen verlustfrei kodiert und
dekodiert. Das prüft die Speicherung. Ein neuer GE-Sichttest für Wasser, die ungeraden
Winkelcodes und die Auswahl der Distanztexturen wurde nicht durchgeführt.

### Rechner reproduzieren

Mit Python und NumPy im Projektverzeichnis:

```powershell
python research/ground_channels.py "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data"
```

Das Skript prüft die drei Original-GDMs, die Kanaldefinitionen und die Overlay-Reihenfolge
und schreibt `dist/Bodenkanaele-mapUS.html`. Der Offline-Rechner zeigt pro Rohwert die
vier Gruppen, alle elf Bits, die dazu passenden XML-Muster und die gezählten Pixel.
