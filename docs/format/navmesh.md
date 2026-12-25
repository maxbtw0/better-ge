# Navigationsmesh erzeugen

Binärformat: [i3d-shapes.md](i3d-shapes.md), Abschnitt 6. Hier steht, wie der GE 10.0.14 das Mesh berechnet. Umsetzung:
`crates/navmesh` (Berechnung), `scene::navmesh` (Quellen und Node), Fenster „Erstellen → Navigations Mesh…“.

**Stand:** 255 von 255 Fällen (15 Szenen × 17 Parametersätze), dazu Objekte und Terrain, sind bitgleich mit dem GE
(Ecken, Polygone, Nachbarn, Bereich) [V]. Testdaten: `research/navmesh/`, Protokoll: T26 in [ge-tests.md](../ge-tests.md).

## Pipeline [V]
Der GE nutzt Recast (Texte in der `editor.exe`): voxelisieren → niedrige Hindernisse → Kanten → niedrige Decken → Kompaktfeld →
Erosion → Distanzfeld → Regionen (Wasserscheide) → Umrisse → Polygone mit höchstens 6 Ecken. Die Ecken liegen auf dem
Zellgitter: `bbMin + (x · cellSize, y · cellHeight, z · cellSize)`. Ein Detail-Mesh gibt es nicht.

Besonderheiten gegenüber aktuellem Recast:
- **Beschneiden:** ältere Fassung, jede Zelle schneidet das Dreieck einzeln. Auch Dreiecke, die eine Zelllinie nur berühren,
  füllen die Zelle.
- **Verschmelzen von Spans:** Es zählt die Fläche, die zuletzt gerastert wurde. In Recast gewinnt „begehbar“. Folge: Eine Wand oder
  Stufenkante, die nach dem Boden kommt, sperrt ihre Zellen. Die Quaderstufen der Testszene verbinden sich deshalb nicht, auch unter
  „Max. Anstieg“.
- **Aufrunden:** `walkableClimb = ceil(maxClimb / cellHeight)`, auch Höhe und Radius werden aufgerundet.
- Der Kantenfilter kostet am Rand eine weitere Zelle zusätzlich zum Radius.

## Parameter [V]
| Dialog | Vorgabe | Bedeutung |
|---|---|---|
| Zellgröße / Zellhöhe | 0,3 / 0,2 | m. Alle Navmeshes des Basegames: 0,15 / 0,2 |
| Höhe / Radius / Max. Anstieg | 2 / 0,3 / 0,9 | m |
| Neigungslimit | 45 | Grad. Die Skriptfunktion `buildNavMesh` erwartet Radiant |
| Shape Build Mask | ff | UND mit `buildNavMeshMask` ≠ 0, nur die unteren 8 Bits |
| Terrain Detail | 100 % | 100 / 50 / 25 / 12,5 % = jeder 1. / 2. / 4. / 8. Höhenpunkt |
| Culling Info Layer | infoLayer, Kanäle 1 | siehe Terrain |
| Min. Bereichsgröße / verschmolzener Bereich | 25 / 20 | **m²** (Schwelle in Zellen: Wert / Zellgröße²) |
| Max. Kantenlänge | 12 | m, nur Außenkanten |
| Max. Kantenfehler | 1,5 | Zellen |

## Quellen [V]
- Alle Shapes unter dem Wurzelknoten, Dreiecke in dessen lokalem Raum. Der Dialog nimmt die ganze Szene.
- Unsichtbare Shapes, `nonRenderable` und Kinder unsichtbarer Gruppen zählen mit. Shapes ohne CPU-Mesh-Bit ebenfalls (das Spiel
  verlangt es nur für `navigation@shape`).
- Nur Dreiecke mit der Vorderseite nach oben sind begehbar. `doubleSided` ändert nichts, gespiegelte Objekte (negative Skalierung)
  fallen weg.
- **Terrain:** zwei Dreiecke je Zelle, Diagonale von (x, z) nach (x + 1, z + 1). Der Info-Layer **behält** Zellen, bei denen eines der
  Kanal-Bits gesetzt ist; abgefragt wird die Ecke mit den kleinsten Koordinaten. Fehlt der Layer, zählt das ganze Terrain und der GE
  warnt.
- [H] Shapes in Referenzdateien: nicht geprüft, Better GE lässt sie aus.

## Bedeutung der Masken-Bits
- [V] Die Bits haben keine Namen. Weder `collisionMaskFlags.xml` noch `scriptBinding.xml`, die Lua-Quellen oder der GE beschreiben sie.
  Es zählt nur, ob Shape-Maske und Dialog-Maske ein gemeinsames Bit haben.
- [V] Im Basegame (1.26) tragen alle 20 Navmesh-Shapes in 17 Dateien `fe`, für alle Tierarten gleich. Einzige Ausnahme ist ein
  Ladewagen mit `e`. `fe` trifft jede Dialog-Maske außer `1`, mit der Vorgabe `ff` also dasselbe wie `ff`.
- Bit 23 der **Kollisionsgruppe** (`ANIMAL_NAV_MESH_BLOCKING`, `0x800000`) ist etwas anderes: Es sperrt Flächen, wenn das Spiel selbst ein
  Navmesh für eine Weide erzeugt.

## Agent-Werte je Tierart
Aus `sdk/xmlDoku/character/animals.xml` (`navMeshAgent`):

| Tier | Höhe | Radius | Max. Anstieg | Neigung |
|---|---|---|---|---|
| Kuh | 1,6 | 0,9 | 1,0 | 20 |
| Schwein | 1,0 | 0,6 | 0,8 | 15 |
| Schaf, Ziege | 1,4 | 0,75 | 1,3 | 25 |
| Pferd | 2,0 | 1,0 | 1,5 | 20 |
| Huhn | 0,6 | 0,2 | 2,0 | 35 |

[V] Vier fertige Navmeshes des Basegames lassen sich aus ihrer Quell-Shape Polygon für Polygon nachbauen (`pigBarn`, `chickenCoop01`
bis `03`, Test `animal_presets_rebuild_basegame_barns`). Der Radius entspricht der Tabelle. Zellgröße 0,15 / 0,2, Kantenfehler 0,1 bis 0,3.
Die **Neigung** stimmt nicht mit der Tabelle überein: `pigBarn` braucht mindestens 35°, mit 15° fällt die Rampe zum Futter weg. Die
Vorlagen setzen deshalb 45°. Höhe und Anstieg sind an den ebenen Flächen nicht ablesbar.
[H] `farmStable`, `farmShed04`, `shack` und `animalTrader` ließen sich mit diesen Werten nicht nachbauen.

## XML [V]
`<NavigationMesh name nodeId shapeId/>` am Ende der Szene. Findet der GE keine begehbare Fläche, legt er den Node ohne Polygone an.
Better GE meldet das stattdessen.

## Unterschiede in Better GE
- „Nur ausgewählte Objekte“ grenzt die Quellen ein.
- „Aktualisieren“ rechnet im lokalen Raum des vorhandenen Nodes, seine Transformation bleibt.
- Obergrenze 16 Mio. Rasterzellen (1200 × 1200 m bei 0,3 m).
- Vorlagen je Tierart setzen Agent-Werte, Neigung 45°, Zellgröße 0,15 / 0,2, Kantenfehler 0,1 und Maske `fe`.
