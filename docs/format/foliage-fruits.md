# LS25 · Die elf Kanäle von densityMap_fruits

**mapUS speichert pro Pixel genau einen Typ, eine Zustandsnummer und ein Zusatzbit.**
Auf dieser Map teilen sich 26 Spielfrüchte einschließlich Wiese und vier Dekotypen dieselbe Datei.
Bei zehn Typen schaltet das Zusatzbit eine zweite Ebene für abgelegtes Pflanzenmaterial ein.
Die Nummer einer Wachstumsstufe ergibt sich erst aus der XML des jeweiligen Typs.

**Belege** · [V] Dateiinhalt und Rechnung, bei GDM mit byteidentischem Roundtrip. [Lua] Befund aus den
lokalen dekompilierten LS25-Skripten, Zeilenangaben relativ zu `LS25_scripts_decompiled/`.
[GE] protokollierter Test im GIANTS Editor. [H] unbestätigte Deutung.

## Welche Datei entscheidet was? [V, Lua]

`mapUS.xml:3` verweist auf `mapUS.i3d`. Der Abschnitt steht in `mapUS.i3d:9585–9616`
unter `TerrainTransformGroup / Layers / FoliageSystem`. Ausschnitt mit dem siebten Eintrag:

```xml
<FoliageMultiLayer densityMapId="640" numChannels="11" numTypeIndexChannels="6" compressionChannels="6">
    <!-- Positionen 1 bis 6 ausgelassen -->
    <FoliageType name="wheat" foliageXmlId="588"/>
    <!-- Positionen 8 bis 30 ausgelassen -->
</FoliageMultiLayer>
```

| XML-Wert | Bedeutung im Beispiel |
|---|---|
| `densityMapId="640"` | Schlüssel in `<Files>` derselben i3d. Zeile 649 nennt `$data/maps/mapUS/data/densityMap_fruits.png`. Auf der Platte liegt `densityMap_fruits.gdm`. 640 ist lokal, bei mapEU steht 360, bei mapAS 706. |
| `numChannels="11"` | Elf logische Bits pro Pixel, Werte 0–2047. Die komprimierte Datei belegt je nach Inhalt unterschiedlich viel Platz. |
| `numTypeIndexChannels="6"` | Die sechs niederwertigsten Bits wählen den Typ. 0 bedeutet kein Typ. 1–30 sind zugewiesen, 31–63 in dieser i3d frei. |
| `compressionChannels="6"` | Trennung **vor** Kanal 6. Pro 32 × 32 Pixel großem Block werden Typ (6 Bit) und Zustandsdaten (5 Bit) separat kodiert. Das erzeugt keine weiteren Kanäle. |
| `FoliageType` an Position 7 | Die Reihenfolge der Geschwister innerhalb **dieses** MultiLayers legt den Typindex fest. Auch Dekoration zählt. |
| `name="wheat"` | Name der Terrain-Ebene. Das Spiel sucht sie mit dem Namen aus `fruitType#name` der Pflanzen-XML. |
| `foliageXmlId="588"` | Zweiter Dateischlüssel. Zeile 51 verweist auf `$data/foliage/wheat/wheat.xml`. Dort stehen Pflanzeneigenschaften, Ebenen, Zustände und Darstellung. |

[V] Im FS25-Header (`"MDF`, Offsets ab 0) stehen an Byte 11 die Kanalzahl 11, an 12 die
Bereichszahl 2, an 13 die Typbreite 6 und an 16 die Bereichsgrenze 6. Die beiden Sechsen sind
getrennte Felder. Ein GDM-Block kann beispielsweise einen einzigen Typ und mehrere Zustände enthalten.
Details in [terrain.md](terrain.md). [H] Ob die Engine bei diesem Layer beliebige abweichende
Grenzen akzeptiert, wurde nicht getestet.

## Jeden Kanal lesen [V, GE]

Kanal 0 ist das niederwertigste Bit. Die Binärdarstellung liest man von links nach rechts als
`H | ZZZZ | TTTTTT`. Mehrere gesetzte Bits innerhalb einer Gruppe **addieren** sich.

| Kanal | Maske | Beitrag zum Pixel | Beitrag zum jeweiligen Feld |
|---:|---:|---:|---|
| 0 | `0x001` | 1 | Typ +1 |
| 1 | `0x002` | 2 | Typ +2 |
| 2 | `0x004` | 4 | Typ +4 |
| 3 | `0x008` | 8 | Typ +8 |
| 4 | `0x010` | 16 | Typ +16 |
| 5 | `0x020` | 32 | Typ +32 |
| 6 | `0x040` | 64 | Hauptzustand +1 |
| 7 | `0x080` | 128 | Hauptzustand +2 |
| 8 | `0x100` | 256 | Hauptzustand +4 |
| 9 | `0x200` | 512 | Hauptzustand +8 |
| 10 | `0x400` | 1024 | Zweite Ebene H, wenn der Typ sie definiert |

```text
T = pixel & 63
Z = (pixel >> 6) & 15
H = (pixel >> 10) & 1
pixel = T + 64 * Z + 1024 * H
```

| Pixel | H · Z · T | Lesart |
|---:|---|---|
| 0 | `0 0000 000000` | Alle Felder leer. |
| 65 | `0 0001 000001` | `decoFoliage`, Variante 1 `smallDenseMix`. |
| 259 | `0 0100 000011` | `meadow`, Zustand 4 `harvestReady`. 4.447.785 Pixel auf mapUS. |
| 461 | `0 0111 001101` | `sunflower`, Zustand 7 `greenBig2`. Alle 27.510 Sonnenblumenpixel der Karte. [GE T4] |
| 519 | `0 1000 000111` | `wheat`, Zustand 8 `harvestReady`. [GE T4] |
| 587 | `0 1001 001011` | `potato`, Zustand 9 `cutHaulm`, keine Ablage. Rechenbeispiel. |
| 1611 | `1 1001 001011` | Dieselbe Kartoffel mit eingeschalteter Ablage. Rechenbeispiel. |

**Warum die Maske 15 wichtig ist.** Bei 1611 liefert `pixel >> 6` den Wert 25.
Das sind `9 + 16`, also Zustand 9 und H = 1. Einen 25. Kartoffelzustand gibt es hier nicht.
Kanal 9 allein bedeutet ebenfalls keine Erntereife. Zustand 8 ist bei Weizen reif, bei Kartoffeln
bereits abgeerntet und bei Raps `greenBig2`.

## Alle 30 Einträge in i3d-Reihenfolge [V, Lua]

**T** ist der GDM-Index, **XML** die `foliageXmlId`. **Lua** ist die abgeleitete Nummer
bei erfolgreichem Laden der unveränderten Standardliste und mapUS ohne Mods. **Z** zählt die
`foliageState`-Einträge der ersten Ebene, gültige Nummern 1 bis Z. **Reif** und **Schnitt**
nennen die XML-Markierungen `isHarvestReady` und `isCut`. Das sind keine Zusagen, dass
ein bestimmtes Gerät diese Pflanze bearbeiten kann. **H** bezeichnet die Ebene `<name>_haulm`,
bei „Häcksel“ zusätzlich `chopperUseHaulm="true"`.

| T | name | XML | Lua | Z | Reif | Schnitt | H |
|---:|---|---:|---:|---:|---|---|---|
| 1 | decoFoliage | 582 | – | 15 | – | – | – |
| 2 | decoBushUS | 583 | – | 15 | – | – | – |
| 3 | meadow | 584 | 26 | 6 | 3, 4 | 5 | – |
| 4 | forestPlants | 585 | – | 10 | – | – | – |
| 5 | waterPlants | 586 | – | 8 | – | – | – |
| 6 | grass | 587 | 24 | 6 | 3, 4 | 5 | – |
| 7 | wheat | 588 | 1 | 10 | 8 | 10 | – |
| 8 | canola | 589 | 3 | 11 | 9 | 11 | – |
| 9 | barley | 590 | 2 | 10 | 8 | 10 | – |
| 10 | maize | 591 | 5 | 10 | 7 | 9, 10 | – |
| 11 | potato | 592 | 8 | 9 | 9 | 8 | Kraut |
| 12 | sugarBeet | 593 | 11 | 11 | 11 | 10 | Kraut |
| 13 | sunflower | 594 | 6 | 10 | 8 | 10 | – |
| 14 | soybean | 595 | 7 | 9 | 7 | 9 | – |
| 15 | oilseedRadish | 596 | 25 | 2 | 2 | – | – |
| 16 | poplar | 597 | 17 | 15 | 14 | 15 | – |
| 17 | oat | 598 | 4 | 7 | 5 | 7 | – |
| 18 | sugarCane | 599 | 12 | 11 | 11 | 10 | Kraut |
| 19 | cotton | 600 | 13 | 12 | 9 | 11 | – |
| 20 | sorghum | 601 | 14 | 7 | 5 | 7 | – |
| 21 | beetRoot | 602 | 18 | 8 | 5 | 7 | Kraut |
| 22 | carrot | 603 | 19 | 8 | 5 | 7 | Kraut |
| 23 | parsnip | 604 | 20 | 8 | 5 | 7 | Kraut |
| 24 | grape | 605 | 15 | 14 | 10, 11 | 12, 13 | – |
| 25 | olive | 606 | 16 | 13 | 9, 10 | 11, 12 | – |
| 26 | riceLongGrain | 607 | 10 | 8 | 6 | 8 | Häcksel |
| 27 | rice | 608 | 9 | 7 | 5 | 7 | Häcksel |
| 28 | greenBean | 609 | 21 | 7 | 5 | 7 | Häcksel |
| 29 | pea | 610 | 22 | 7 | 5 | 7 | Häcksel |
| 30 | spinach | 611 | 23 | 10 | 6, 7 | 9, 10 | – |

## Vom Pixel zur Spiellogik

### 1. Datei, Terrain-Ebene und Frucht verbinden [Lua]

- `fruits/FruitTypeManager.lua:57–85,116–171` liest zuerst die Map-Einträge ein, verarbeitet
  `$data/maps/maps_fruitTypes.xml` in Reihenfolge, ersetzt gleichnamige Einträge und hängt
  weitere an. So kommt `meadow` aus `mapUS.xml:71–73` hinter die 25 Standardfrüchte.
  Die Reihenfolge dieser Liste bestimmt `desc.index`. Eine Füllgutnummer ist nochmals eine eigene ID.
- `fruits/FruitTypeDesc.lua:169–196` behält den Originalnamen als `layerName`, verwendet die
  Großschreibung für den Frucht- und FillType-Namen und prüft auf ein passendes Füllgut.
- `FSBaseMission.lua:1300–1344` ruft `getTerrainDataPlaneByName` für Haupt- und gegebenenfalls
  Krautebene auf. ID und Index werden separat gespeichert. `FruitTypeManager.lua:518–523`
  ordnet dem Dichteindex den Fruchtdeskriptor zu.
- `field/FieldState.lua:95–106` fragt zuerst `getDensityTypeIndexAtWorldPos` und dann bei bekanntem
  Fruchttyp `getDensityStatesAtWorldPos` ab. `FruitTypeDesc.lua:831–838` verschiebt diesen
  Zustandswert um `startStateChannel` und maskiert auf `numStateChannels` Bits. Die Engine liefert
  die Typinformation hier bereits getrennt. Wer direkt die GDM liest, muss die sechs Typbits selbst abtrennen.

### 2. Drei verschiedene Kanalnummern auseinanderhalten [V, Lua]

Alle 30 XMLs haben in der ersten `foliageLayer` den Offset 0 und die Breite 4.
Die zehn zweiten Ebenen haben `name="haulm"`, Offset 4, Breite 1 und je genau einen `foliageState`.

| Bezugssystem | Hauptzustand | Ablage |
|---|---|---|
| Entpacktes GDM-Pixel | Bits 6–9 | Bit 10 |
| `densityMapChannelOffset` in der Pflanzen-XML | 0 ab Beginn der Zustandsdaten | 4 ab Beginn der Zustandsdaten |
| `DensityMapModifier` in Lua | Start 0, Länge 4 auf z. B. `potato` | Start 0, Länge 1 auf `potato_haulm` |

`FruitTypeDesc.lua:206–217,467,644–654` zieht beim zweiten Layer die Hauptbreite ab, hier
`4 − 4 = 0`. Der Modifier bekommt eine eigene Ebenen-ID. Das erklärt den scheinbaren Widerspruch
zwischen Bit 10, Offset 4 und Lua-Start 0. Die offizielle Dokumentation zeigt dieselbe
Umrechnung. [GIANTS · FruitTypeDesc, Zeilen 265–279](https://gdn.giants-software.com/documentation_scripting_fs25.php?category=38&class=410&version=script)

### 3. Was ein Hauptzustand auslöst [V, Lua]

`FruitTypeDesc.lua:219–379` nummeriert die tatsächlichen `foliageState`-Elemente der ersten Ebene
ab 1 und liest ihre Attribute. XML-Kommentare, Defaults, Shapes und LODs zählen nicht mit.
0 hat keinen Eintrag. `invisible` kann dagegen eine ausgesäte Pflanze mit Zustand 1 sein.
Bei Reis ist Zustand 1 bereits `greenSmall`. Bei Deko wählt Z eine Variante.

| Weizen Z | XML-Name | Ausgewählte Bedeutung |
|---:|---|---|
| 1 | invisible | unsichtbar, wächst, striegel- und hackbar |
| 2 | greenSmall | wächst, striegel- und hackbar |
| 3 | greenSmall2 | wächst, striegel- und hackbar |
| 4 | greenMiddle | striegelbar, durch Räder zerstörbar |
| 5 | greenMiddle2 | striegelbar, durch Räder zerstörbar |
| 6 | greenBig | wächst, durch Räder zerstörbar |
| 7 | greenBig2 | `isForageReady` für die Futterernte |
| 8 | harvestReady | `isHarvestReady`, Bodenwechsel `HARVEST_READY` |
| 9 | dead | `isWithered` |
| 10 | harvested | `isCut`, auch Zielzustand für Radschäden |
| 11–15 | – | kein entsprechender XML-Eintrag |

Die Eigenschaften sind Regeln zu Z. Ein eigenes Bit für Reife, Welke, Wasserbedarf, Radschäden,
Ertragsfaktor oder den Monat existiert in dieser Datei nicht.

- `isGrowing` zählt für `numGrowthStates`. `numFoliageStates` umfasst auch die übrigen Zustände.
  `getIsGrowing` prüft zusätzlich anhand der Grenzen für Ernte und Vorbereitung (`FruitTypeDesc.lua:717 ff.`).
  `growth/GrowthSystem.lua:151–158,189–218` übergibt je nach Modus saisonale oder tägliche
  Übergänge an die Engine. Der nächste Zustand ist daher nicht zwingend Z + 1.
- `FruitTypeDesc.lua:468–514,689–695` wertet explizite `harvest/transition` über Namen aus.
  Mais hat die Übergänge 5 → 9, 6 → 9 und 7 → 10, Spinat 6 → 9 und 7 → 10.
  Ohne Übergangsliste verwendet Lua die markierten Futter- und Erntebereiche und `cutState`.
  `getIsHarvestReady` und `getIsHarvestable` prüfen unterschiedliche Tabellen.
- `isDestructibleByWheel` markiert mögliche Ausgangszustände, `isDestructedByWheel` das Ziel.
  `isPreparable` und `isPrepared` unterscheiden analog zwischen vorbereitbar und vorbereitet.
  `regrowthStart` kennzeichnet den Wiederaustrieb. `isWeed` bei Reben oder Oliven bezeichnet
  einen Zustand dieser Pflanze. Die allgemeine Unkrautkarte wird separat gelesen.

### 4. Was Kanal 10 wirklich steuert [V, Lua]

**Kartoffel** · In `potato.xml` heißt Stufe 6 `harvestReady`, trägt aber `isPreparable`.
Erst Stufe 9 `cutHaulm` trägt `isPrepared` und `isHarvestReady`. Stufe 8 ist `harvested`.
Bei Zuckerrübe und Zuckerrohr läuft die Vorbereitung von 8 auf 11.
Bei Karotte, Pastinake und Roter Bete existiert ebenfalls eine Ablageebene, doch
die XML markiert bereits Zustand 5 als erntereif und definiert keinen `isPreparable`-Zustand.

- `utils/FSDensityMapUtil.lua:2432–2466` schreibt bei der Vorbereitung den Hauptzustand
  `preparedGrowthState` in die Arbeitsfläche. Für die Ablage kann es eine versetzte Fläche
  mit eigenen Koordinaten und eigenem Filter geben. Dort wird der zweite Layer auf 1 gesetzt.
  Daraus folgt, dass `cutHaulm` und die Ablage räumlich auseinanderfallen können.
- `vehicles/specializations/Cutter.lua:657–658` und `Combine.lua:738,1010` verwenden
  bei den entsprechenden Früchten den Häckselpfad. `utils/FSDensityMapUtil.lua:1978–2003`
  setzt die Ablage auf 1, gefiltert auf Hauptzustand > 0. Das erklärt die vier Häckseltypen.
- `field/FieldUpdateTask.lua:330–351,431–433` kann die Ablage löschen, die Hauptstufe
  separat schreiben und für Schnittzustände mit Krautebene die Ablage setzen.
  Beim Leeren der Frucht setzt der gezeigte Pfad den Typindex explizit auf 0.

Für die übrigen 20 Typen definiert ihre XML keine zweite Ebene. Ein gesetztes H wäre dort
ein Rohwert ohne belegte Bedeutung. [H] Wie die native Engine solche Kombinationen darstellt
oder bereinigt, ist offen.

## Abgrenzung zur mapUS.xml und zu den Nachbarebenen

[V, Lua] `mapUS.xml:88–103` und `terrainDeformation/FoliageSystem.lua:28–82,162–189`:

- `decoFoliages` benennt bearbeitbare Deko. `startChannel="0" numChannels="4"` greift auf
  das lokale Zustandsfeld zu. `decoFoliage`, `forestPlants` und `waterPlants` sind als
  `mowable="true"` markiert. `grassShort` verweist auf `decoFoliage`, Zustand 9
  (`grassSmall`, Pixel 577). `decoBush` liegt auf einer eigenen GDM.
- `paintableFoliages` nennt `meadow`, `decoBushUS` und `decoFoliage`. Auffälligkeit im
  vorliegenden Skriptstand: `mission00.lua:63–65` und die XML verwenden `numStateChannels`.
  `FoliageSystem.lua:34` liest dagegen `numChannels` mit Standardwert 4. Auf mapUS ergibt
  das dieselbe Breite. Andere Werte sollte man in der laufenden Version prüfen.
- `mapUS.i3d:9582–9622` führt zusätzlich 639 `groundFoliage` (4 Bit), 641 `weed` (4 Bit)
  und 642 `stones` (3 Bit). Sie besitzen jeweils einen Typ und 0 Typbits. Dadurch können
  sich z. B. Weizen und Unkraut überlagern. Boden, Spritzung und weitere Feldwerte fragt
  `field/FieldState.lua:110 ff.` gesondert ab.
- Die Elternattribute `cellSize="8"`, `graphicsCellScale="2"`, `objectMask="16711935"`
  (`0x00FF00FF`) und `decalLayer="0"` gehören zum `FoliageSystem`. Der Konstruktor
  in `i3d/FoliageXmlUtil.lua:2–29` fragt Zellgröße, Objektmaske und Decal-Ebene getrennt von
  Kanalzahl, Offset und Typindex ab. [H] Eine 16-m-Grafikzelle durch 8 × 2 ist das Modell
  von Better GE. Die genaue Engine-Auswertung von Skalierung, Maskenbits und Decal-Sortierung
  ist aus diesem Lua-Code nicht ersichtlich.

## Befunde und Konsequenzen für Map-Umbauten

- **[V] Originale** · `densityMap_fruits.gdm` von mapUS, mapEU und mapAS jeweils
  4096² Pixel, 32² pro Block, 11/6/6. `research/terrain/gdm.py` hat jede Datei nach dem
  Dekodieren byteidentisch erzeugt. Kein Pixel dieser drei Ausgangskarten hat H = 1.
  Die Zuordnung des Zusatzbits folgt aus XML und Lua. Ein eigener GE-Sichttest mit H = 1 steht aus.
- **[V] Mehrdeutige Rohwerte** · Auf mapUS haben 98.644 Pixel T = 0 bei Z > 0, davon 98.524
  den Wert 512. Umgekehrt haben 4.386 Pixel T > 0 bei Z = 0. Bei 83 weiteren Pixeln ist
  Z größer als die Anzahl der XML-Zustände (39 Wiese, 30 Gras, 13 Wasserpflanzen, 1 Waldboden).
  [H] Herkunft und sichtbare Wirkung sind unklar. Daher Rohwerte bei verlustfreier Bearbeitung erhalten.
- **[GE] Reihenfolge** · [T4 und T19](../ge-tests.md) bestätigen die Zuordnung für ausgewählte
  Typen und die Erweiterung auf 12/7/7 im GE. Einfügen in der Mitte oder Umordnen erfordert
  ein Umsetzen der betroffenen Typnummern. Auch beim Umbau der Bitbreite muss das vollständige
  Zustandsfeld inklusive H verschoben werden. 11/7 ließe nur vier Bits übrig.
- **[Lua] Zwei Grenzen** · 33 freie Typplätze sind die Kapazität der statischen GDM.
  `FruitTypeManager.lua:6,139–143` verwendet separat `SEND_NUM_BITS = 6` und prüft
  beim Laden der Standardliste auf 63. Das anschließende Anhängen von Map-Typen in
  Zeilen 166–170 zeigt dort keine zweite Prüfung. Aus einer größeren GDM folgt keine
  nachgewiesene Multiplayer-Unterstützung für 127 Spielfrüchte.

## Lokal nachprüfen

Im Projektordner erzeugt dieser Aufruf mit Python und NumPy die interaktive Übersicht für
alle 284 Hauptzustände und zehn Zusatzebenen. Die Eingabedateien werden nur gelesen.

```powershell
python research/fruit_channels.py "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data"
```

Ausgabe in `dist/Fruchtkanaele-mapUS.html`. Die Ansicht zeigt die Originalhäufigkeit jedes Werts,
die XML-Pfade und Zustandsattribute. Kombinationen lassen sich ausprobieren, auch wenn sie in
der ausgelieferten Karte nicht vorkommen.
