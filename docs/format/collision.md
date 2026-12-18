# Kollisionsdaten (`tm` / `cm`-Attachments)

Vorgekochte Physikdaten hängen an Shapes vom Typ 1 (`i3d-shapes.md`, Abschnitt Attachments). GE erzeugt sie mit
**Bullet Physics** (Single Precision). Better GE kocht sie selbst nach: Crate `collision`, eingebunden beim Speichern
(`scene::cooking`). Quelle der Bullet-Teile: github.com/bulletphysics/bullet3 (zlib, `crates/collision/LICENSE-bullet.txt`).

Status: [V] = byte-identisch gegen alle Attachments von mapUS (GE 10.0.14), [H] = Hypothese/teilweise.

In-Game-Test T18 (Nutzer): Ein von Better GE gekochtes `tm` (Minimod Gartenhütte, Preset PLACEABLE_BUILDING) lädt
ohne Fehler/Warnungen im `log.txt` und blockiert wie erwartet. `cm` ist in-game noch nicht geprüft.

## Wann welches Attachment [V 849/849 mapUS]
Pro Scene-Node `<Shape>`, effektiver Rigid-Body-Typ = eigener Typ (`static`/`dynamic`/`kinematic`), sonst bei
`compoundChild="true"` der Typ des nächsten Vorfahren mit Typ, ohne solchen Vorfahren **static** (auch mit
`collision="false"`).
- static ohne `trigger` → `tm` (flags 1)
- dynamic, kinematic oder static mit `trigger="true"` → `cm` (flags 2)
- Nutzen mehrere Nodes denselben Shape, bekommt er alle nötigen, Reihenfolge `tm` vor `cm`.

Gekocht wird aus den Shape-lokalen Positionen (ohne Node-Skalierung; GE warnt bei skalierten Kollisionen).

## `tm` v3 – Triangle Mesh [V 701/701]
```
"tm" 03 00 · u32 totalSize · u32 numVertices · u32 numIndices
f32[3] vertices[numVertices]          // geschweißt, s. u.
u16 indices[numIndices]               // u32 bei numVertices > 65536 [H, kein Beispiel]; pad auf 4 mit 0
btQuantizedBvh:
  f32[4] bvhAabbMin, bvhAabbMax, bvhQuantization   // w = 0
  i32 curNodeIndex · i32 1 (useQuantization) · i32 0 (leafNodes, nach Build geleert)
  i32 nodeCount (= 2·numTriangles) · i32 0 (traversalMode stackless) · i32 subtreeCount
  Node[nodeCount]: u16 qmin[3], u16 qmax[3], i32 escapeOrTriangle   // ungenutzte Knoten 0
  Subtree[subtreeCount]: i32 rootNodeIndex, i32 subtreeSize, u16 qmin[3], u16 qmax[3]
btTriangleInfoMap:
  f32 convexEps 0, planarEps 0.0001, equalVertexThreshold 1e-8, edgeDistanceThreshold 0.1, zeroAreaThreshold 1e-8
  u32 numTriangles · u32 1
  Info[numTriangles]: u8 flags, u8 (uninitialisiert), i16 angle[3] (V0V1, V1V2, V2V0)
u32 0
```
- **Schweißen:** alle Vertices mit MSVC-`std::sort` (Introsort) und Toleranzvergleich (|Δ| > 1e-4 pro Achse,
  x → y → z) sortieren, gleiche Nachbarn zusammenfassen. Position = die des Vertex mit dem **höchsten** Originalindex.
  Da der Vergleich keine strenge Ordnung ist, hängt das Ergebnis vom Sortieralgorithmus ab (Port: `msvc_sort.rs`).
  Dreiecke mit zusammengefallenen Ecken entfallen; Reihenfolge der übrigen bleibt.
- **BVH:** `btOptimizedBvh::build` über die geschweißten Dreiecke, AABB = exakte Mesh-AABB, Quantisierungsmarge 1.0
  (wirksam 2.0), `MAX_SUBTREE_SIZE_IN_BYTES` 2048.
- **Edge-Info:** `btGenerateInternalEdgeInfo` (BVH-Abfrage pro Dreieck). Flag-Byte = `0x40` (Eintrag vorhanden) |
  Bullet-`TRI_INFO_*`; Dreiecke ohne Nachbarkante: Flags 0, Winkel 32767. Winkel `round_ties_even(a · (1/2π) · 32767)`
  in f32 (162 879/162 879 Winkel). `normalize()` ist der skalare Pfad (`/ length`), nicht `rsqrt`.
- Uninitialisiert (bei GE pro Lauf verschieden, Test T2): nur das zweite Byte jedes Info-Eintrags. Wir schreiben 0.

## `cm` v4 – Convex Hull [H, teilweise V]
```
"cm" 04 00 · u32 numVertices
f32 margin · f32 volume · f32[3] centerOfMass
f32[9] inertia      // um den Shape-Ursprung, geteilt durch das Volumen, zeilenweise
f32[3] vertices[numVertices]
```
- **Vertices + Margin:** `btConvexHullComputer::compute(positions, shrink 0.04, shrinkClamp 0.2)`, Margin = tatsächlich
  angewandter Shrink (= min(0.04, 0.2 · Abstand Schwerpunkt → nächste Fläche)). Vertices in Ausgabereihenfolge.
  [V] Margin 140/148, Vertices 75/148 bitgleich.
- **Massenwerte:** aus der unverkleinerten Hull (`shrink 0`), Dreiecksfächer pro Fläche. Abweichung ≤ 7e-7 relativ
  (f32-Rundung), bitgleich 35–53/148 je Feld.
- **Flache Hull** (Volumen 0): GE schreibt Margin `0.04 · 0.001`, Volumen 0, Schwerpunkt/Trägheit NaN, Vertices der
  unverkleinerten Hull [V tipCollisionShape]. Wird so übernommen.
- **Offen:** GE dünnt danach weitere Punkte aus (fast kollineare/koplanare Punkte, Entfernen rückwärts per
  „mit letztem Element tauschen“); Kriterium unklar („Abstand zur Hull der übrigen < Margin“ trifft 88/140).
  6 Sonderfälle (sehr dünne Platten, Bälle) laufen bei GE über einen anderen Pfad (kleinere Margin, wenige Punkte,
  Massenwerte der reduzierten Hull). Unsere Hull ist gültig und enthält höchstens zusätzliche Punkte.
  Prüfung im GE: Test T17.
