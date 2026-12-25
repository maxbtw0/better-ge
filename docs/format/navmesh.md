# Navigationsmesh erzeugen

Binärformat: [i3d-shapes.md](i3d-shapes.md), Abschnitt 6. Hier steht, wie der GE 10.0.14 das Mesh berechnet. Umsetzung:
`crates/navmesh` (Berechnung), `scene::navmesh` (Quellen und Node), Fenster „Einfügen → Navigations Mesh…“.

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
| Max. Kantenfehler | 1,3 | Zellen |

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

## XML [V]
`<NavigationMesh name nodeId shapeId/>` am Ende der Szene. Findet der GE keine begehbare Fläche, legt er den Node ohne Polygone an.
Better GE meldet das stattdessen.

## Unterschiede in Better GE
- „Nur ausgewählte Objekte“ grenzt die Quellen ein.
- „Aktualisieren“ rechnet im lokalen Raum des vorhandenen Nodes, seine Transformation bleibt.
- Obergrenze 16 Mio. Rasterzellen (1200 × 1200 m bei 0,3 m).
