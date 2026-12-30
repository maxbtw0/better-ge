# FS22-Maps für FS25

Unterschiede zwischen einer FS22-Map und den Basegame-Maps des FS25, soweit der Konverter
(`crates/scene/src/map_upgrade/`) sie braucht. Gemessen an Ellerbach (FS22, 2 km) und mapEU/mapUS (FS25).
**Verifiziert** heißt hier: an den Dateien nachgemessen oder in den Spielskripten gelesen. Ein Test im GIANTS Editor
und im Spiel steht aus.

## Raster

| Datei | FS22 | FS25 | Konverter |
|---|---|---|---|
| Höhenmodell | 1025², `unitsPerPixel=2` | 2049², `unitsPerPixel=1` | verdoppelt |
| Weight-Maps | 2048² | 2048² | unverändert |
| `densityMap_fruits` | 4096², 12 Kanäle (6 Typ, 4 Zustand, 2 Haulm) | 4096², 11 Kanäle (6 + 5) | Werte übersetzt |
| `densityMap_ground` | 12 Kanäle (4 Typ, 3–5 Winkel, 3 Spritzung) | 11 Kanäle (4, 3, 3, 1 Wasser) | Werte übersetzt, Winkel bleiben |
| `densityMap_height` | 14 Kanäle (7 + 7) | 12 Kanäle (6 + 6) | leer neu |
| `placementCollisionGenerated` | 1024² | 2048² | verdoppelt |
| `environment`, `placementCollision`, `fieldType` | – | 512², 2048², 4096² | leer neu |

GDM-Dateien des FS22 beginnen mit `!MDF`, die des FS25 mit `"MDF`.

### Höhenmodell (verifiziert)

`n` Stützpunkte werden zu `2n − 1`. Jeder alte Punkt behält seinen exakten 16-Bit-Wert beim doppelten Index, die neuen
liegen auf der Geraden zwischen ihren Nachbarn. Objekte auf dem Boden behalten so ihre Höhe. Der Konverter rechnet nach
dem Verdoppeln zurück und bricht ab, wenn ein einziger Wert abweicht. Größere Maps werden ebenso verdoppelt, bis
`unitsPerPixel` 1 erreicht.

## Werte nach Namen (verifiziert)

Nummern verschieben sich zwischen den Spielen, Namen bleiben fast gleich.

- **Bodentypen** (`maps_fieldGround.xml`): `sown` 6 → 7, `ridge` 9 → 6, `grass` 13 → 14.
- **Wachstumszustände**: `green small` = `greenSmall`. Umbenannt sind `tireTracks` → `harvested` und `cut 2` →
  `cutRolled`. `grassWeed` und `grassClover` aus FS22-Maps werden `harvestReady`.
- Das Spiel liest die Kanäle des Feldbodens aus dem `fieldGround` der Map. Mehr Feldwinkel als die 8 des Basegames
  sind deshalb erlaubt (Ellerbach: 32). **Hypothese**, bis die Map im Spiel läuft.

## Früchte

FS25 liest die Daten einer Frucht aus der Foliage-XML statt aus `maps_fruitTypes.xml` und `maps_growth.xml`.
`<fruitTypes>` nennt nur noch die Dateien. Die Zuordnung der Attribute steht als Tabelle in
`map_upgrade/foliage.rs` (`CROP`, `MARKS`). Periode 1 bis 12 heißen `EARLY_SPRING` bis `LATE_WINTER`, Übergänge nennen
Zustände mit Namen (`startState`, `endState`). `cellSize`, `objectMask` und `decalLayer` stehen am `FoliageSystem`.

## Map-Konfiguration

- Listen einer Map **ergänzen** die des Basegames. Einträge, die der FS25 selbst mitbringt, müssen heraus.
- Abkippbare Güter: 6 Bit, also höchstens 63 zusammen mit den 48 des Basegames.
- `farmlands` darf mit `infoLayer="farmlands"` auf den Layer des Terrains zeigen.
- `missionVehicles` heißt `missions vehicleFilename="…"`, `growth` entfällt.
- NPCs heißen GRANDPA, FORESTER, FARMER, HELPER, ANIMAL_DEALER und FISHERMAN.
- Felder sind Polygone statt Parallelogramme (`scene/src/fields/convert.rs`).

## Kollisionen

Körper ohne `collisionMask` stießen im FS22 mit allem zusammen. FS25 braucht Gruppe und Maske, der Konverter setzt sie
für jeden Körper: `STATIC_OBJECT`, `ROAD` (nach Namen), `TREE` (mit `splitType`), `WATER`, `DYNAMIC_OBJECT` und die
Trigger nach ihren alten Bits.

## Bodentexturen

- **Texturformat (verifiziert, Spiel-Log):** `terrainShader.xml` legt die Texturen aller Layer in je ein `2dArray` für
  Diffuse und Normal Map. Größe, Kompression und Mip-Stufen müssen deshalb überall gleich sein: Diffuse BC7, Normal Map
  **BC1** (FS22: BC7), jeweils 1024² mit 9 Stufen. Sonst meldet das Spiel „Texture array layer … doesn't match the image
  properties of the other layers“, und die Fläche wird schwarz. Behaltene Texturen wandelt `map_upgrade/look.rs` um.
- **Zuordnung (`suggest.rs`):** Der Name entscheidet über das Material (Wald, Gras, Erde, Kies, Sand, Fels, Pflaster,
  Asphalt/Beton), danach das Bild: mittlere Farbe und Kontrast der Diffuse in CIELAB. Gleiche Namen reichen nicht:
  `dirtDark` und `riverMud` des FS22 sind so hell wie `DIRT` des FS25, dessen `DIRTDARK` und `MUD` fast schwarz sind.
  Texturen anderer Basegame-Maps kommen nur bei deutlich besserem Bild zum Zug. Auch eigene Texturen der Map bekommen
  einen Vorschlag, „Original behalten“ bleibt wählbar.

## Füllsorten

- **Vier Texturen (verifiziert, `FillTypeDesc.lua` und Spiel-Log):** `<textures>` braucht `diffuse`, `normal`, `height`
  und `displacement`. Fehlt eine, meldet das Spiel „Failed to create terrain fill layer. Fill type 'X' does not have
  textures defined!“ für jede Sorte aus `densityMapHeightTypes`. `specular` liest FS25 nicht mehr.
- **Format:** im Basegame Diffuse BC7 und Normal Map BC1, je 1024² mit 9 Stufen, Relief BC4 (512² und 32²). Eigene
  Bilder der Map werden umgewandelt und liegen unter `fs22/fillPlanes/`; Originale bleiben nur, wenn Modelle sie
  benutzen. Weicht eine Datei ab, meldet das Spiel dasselbe wie beim Boden (verifiziert, Spiel-Log). Dazu gehören auch
  die Felder im DDS-Kopf, siehe [icons.md](icons.md).
- **Glanz (Hypothese, aus Messwerten):** Der Blaukanal der Normal Map liegt im FS25 bei 0,1–0,33, im FS22 war er die
  Z-Achse (um 0,9). Der Rotkanal der FS22-Specular-Map (0,07–0,13) wandert deshalb dorthin.
- **Relief und Werte** kommen von einer ähnlichen Sorte des Basegames (`fills.rs`): gleiche Diffuse, dann Wörter im Namen
  (Stroh, Silage, Heu, Schwad), dann Schüttwinkel und Aussehen.
- Doppelte Einträge in den Listen der Map fallen weg.

## Gebäudetypen

- **`windTurbine` in Ställen (verifiziert, Spiel-Log):** `baseHusbandry` enthält im FS25 `solarPanels`. Beide
  Spezialisierungen registrieren `updateHeadRotation`, der Typ lädt dann nicht. FS22-Maps drehen damit Lüfter. Der
  Konverter nimmt `windTurbine` heraus, die Lüfter stehen still.

## Pflanzen mit `SEASONAL` (verifiziert an den Shadern beider Spiele)

Im FS22 tönt die Variante ein normales Bild. Im FS25 erwartet sie ein Bild mit vier Jahreszeiten und `mMaskMap` mit dem Umriss
der Blätter, sonst meldet das Spiel „Missing texture 'mMaskMap'“. Der Konverter nimmt `SEASONAL` heraus
(`BILLBOARD_SEASONAL` → `BILLBOARD`), die Pflanzen behalten ihr Aussehen und färben sich nicht mehr um.

## Verdecker des Geländes

`<map>.i3d.terrain.occluders.cache` wird aus dem neuen Höhenmodell berechnet, Aufbau in [terrain.md](terrain.md). Dazu
steht `occNumLODs="0"` im Gelände.

## Felder und Grundstücke (verifiziert am Spiel-Log)

Das Spiel zählt für jedes Feld die Texel der Ebene `farmlands`, deren **Mitte** im Feld liegt. Gehört eines davon zu einem
zweiten Grundstück, meldet es „touches farmland“ und trägt das Feld nicht ein, danach folgt „Missing area for
FieldUpdateTask“. Diese Zählung trifft 19 von 20 Meldungen genau, die letzte bis auf zwei Texel. Der Konverter gibt alle
Texel, die ein Feld berührt, dem Grundstück unter seiner Mitte, zwischen zwei Feldern dem näheren.

## Startliste der Gebäude (aus den Skripten des Spiels, Spieltest steht aus)

- `mapBoundId` → `uniqueId`, doppelte Namen bekommen eine Nummer.
- Gebäude aus der Liste gelten als gespeichert. Den Zaun eines Stalls baut das Spiel dann nicht selbst, ohne Zaun fehlt die
  Lauffläche („Navigation mesh node not defined“). Die Liste nennt deshalb jedes Stück unter `husbandryFence/fence/segment`
  mit `start`, `end` in Weltkoordinaten und `id`, wie in mapUS.

## Szene

- **Trigger-Symbole:** FS22-Maps enthalten sie als blaues Mesh mit `markerIcons_diffuse`. FS25 bindet je Symbol
  `$data/shared/assets/marker/markerIcon*.i3d` als `ReferenceNode` ein (verifiziert in mapEU).
- **Wasser:** `oceanShader` ohne `<Reflectionmap>`, dafür `<Refractionmap withSSRData="true">`, Werte der Teiche von
  mapEU, jede Fläche mit `Environment.onCreateWater`. Einzelheiten in [water.md](water.md). Aussehen im Spiel:
  **Hypothese**.
- **`vehicleShader` in Maps** (Tore, Schilder, Zäune): wie bei Fahrzeugen, die Farben stehen danach fest im Material.
- **modDesc:** `defaultVehicles-`, `defaultHandTools-`, `defaultPlaceables-` und `defaultItemsXMLFilename` sind Pflicht
  (`MapManager.lua`). Fehlende Listen für Handwerkzeuge und Gegenstände legt der Konverter leer an.

Prüfung einer konvertierten Map: `python research/check_converted_map.py <Mod-Ordner>`.

## Abgewählte Pflanzen, Wiese und Weidetypen (Hypothese, Spieltest mit Landersum steht aus)

- „Keine“ leert die Texel der Pflanze. Kennt FS25 die Frucht nicht, entfallen auch ihr Erntegut (Korn, Schwad, daraus
  Gehäckseltes und Getrocknetes, sofern keine andere Frucht es liefert) und alle Nennungen in den XML-Dateien der Mod.
  Früchte von FS25 bleiben säbar, nur die Karte ist leer.
- Die Wiese ist auf jeder Map `meadowUS`, unabhängig von der gewählten Region.
- Eigene Gebäudetypen werden über `parent` in der modDesc bis zu einem Typ des Spiels verfolgt.
- `cowHusbandryPasture` hat in FS25 kein `husbandryMilk` (`sdk/xmlDoku/placeableTypes.xml`, verifiziert). Weiden mit
  `<milk>` bekommen deshalb den Mod-Typ `cowHusbandryPastureMilk`.

## Info-Ebenen (verifiziert: Farmlands und Felder laden im zweiten Start vom 30.12.2026)

FS25 findet eine `<InfoLayer>` nur mit `runtime="true"`. Landersum hatte `farmlands` ohne diese Angabe: „No info layer
'farmlands' defined on terrain!“, danach bricht das Laden ab. Der Konverter setzt sie bei allen Ebenen.
Eigene Gebäudetypen brauchen `className` und `filename="$dataS/…"`, sonst sucht das Spiel das Skript in der Mod.
Gebäude, deren Modell zum FS22-Grundspiel gehört, bekommen es als Kopie unter `extraPlaceables/`.

## Textur-Arrays im `buildingShader` (Absturzursache, im Spiel bestätigt am 30.12.2026)

Die Varianten `USE_TEXTURE_ARRAY` und `USE_TEXTURE_ARRAY_COLOR_MASK` aus `$data/fs19support/shaders/buildingShader.xml`
gibt es in FS25 nicht. Textur, Normal- und Glossmap bleiben dann Arrays auf Plätzen für einfache Texturen („has wrong
type (2darray instead of 2d)“). Beide Abstürze von Landersum enden im Log zwischen der zweiten und dritten dieser
Meldungen des Kuhstalls; ein Start davor überstand dieselbe Stelle. Mit aufgeteilten Arrays lädt die Map.
- Lage = `floor(v + 8)`, V wie in der Shapes-Datei (nicht `1 − v`). Bei `COLOR_MASK` und `u < 0` kommt die Farbe aus
  `mGradientMap`, in der Vorgabe Graustufen des Rotkanals (Regel verifiziert am FS22-Shader, V-Richtung am Bild).
- Der Konverter teilt das Mesh nach Lagen und schreibt jede Lage als einfache Textur mit eigenem Material.

`<decoFoliage>` und `<paintableFoliage>`: Das Spiel liest nur `numChannels` (Vorgabe 4), `numStateChannels` nicht
(verifiziert an `FoliageSystem.lua`). Steine haben drei Kanäle und brauchen die Angabe.

## Missionsskript in der modDesc (verifiziert an SDK-Maps und `MapManager.lua`, Spieltest steht aus)

FS25 hat das Skript unter `$dataS/scripts/mission00.lua`, FS22 unter `$dataS/scripts/missions/mission00.lua`. Mit dem alten
Pfad meldet das Spiel beim Start „Can't load resource“. Die Map lädt trotzdem, weil `Mission00` schon vom Spiel geladen ist.
