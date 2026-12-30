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
