# Kollisionsdaten (`tm` / `cm`-Attachments)

Vorgekochte Physikdaten hängen an Shapes vom Typ 1 (`i3d-shapes.md`, Abschnitt Attachments). GE erzeugt sie mit
**Bullet Physics** (Single Precision). Better GE kocht sie selbst nach: Crate `collision`, eingebunden beim Speichern
(`scene::cooking`). Quelle der Bullet-Teile: github.com/bulletphysics/bullet3 (zlib, `crates/collision/LICENSE-bullet.txt`).

Status: [V] = byte-identisch gegen alle Attachments von mapUS (GE 10.0.14), [H] = Hypothese/teilweise.

In-Game-Test T18 (Nutzer): Ein von Better GE gekochtes `tm` (Minimod Gartenhütte, Preset PLACEABLE_BUILDING) lädt
ohne Fehler/Warnungen im `log.txt` und blockiert wie erwartet. Test T22 (Nutzer): Paletten
mit eigenen `cm` (Dynamic, Verbindung mit Verbindungskind) laden ohne Fehler und verhalten sich normal.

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

## `cm` v4 – Convex Hull [V bis auf Rundung, s. u.]
```
"cm" 04 00 · u32 numVertices
f32 margin · f32 volume · f32[3] centerOfMass
f32[9] inertia      // um den Shape-Ursprung, geteilt durch das Volumen, zeilenweise
f32[3] vertices[numVertices]
```
Verglichen mit 7833 `cm` des Basegames, 147 aus mapUS und 1083 frisch vom GE 10.0.14 gekochten Körpern (Test T21).
Frisch gekochte Kopien von 396 Basegame-Körpern sind bis auf 2 gleich den ausgelieferten, das Basegame ist also ein
gültiger Maßstab.

Ablauf:
1. **Nahe Punkte weg** [V]: Mesh-Positionen der Reihe nach; ein Punkt mit d² < 0,001 (31,6 mm) zu einem schon behaltenen
   entfällt. Damit stimmt die Margin bei allen 7833 (vorher 7569).
2. **Massenwerte** [V] aus der Hull dieser Punkte (`shrink 0`), Dreiecksfächer pro Fläche. Volumen ≤ 2e-6 relativ.
3. **Verkleinerte Hull** [V]: `btConvexHullComputer::compute(…, shrink 0.04, shrinkClamp 0.2)`, Margin = tatsächlich
   angewandter Shrink (= min(0.04, 0.2 · Abstand Schwerpunkt → nächste Fläche)). Vertices in Ausgabereihenfolge.
4. **Fast gerade Ecken weg**: Flächen mit Normalen-Skalarprodukt > 0,999 zu Gruppen zusammenfassen (wie Bullets
   `initializePolyhedralFeatures`), je Gruppe den Umriss bilden (`GrahamScanConvexHull2D`, umlaufend geschlossen). Eine
   Ecke zählt nur, wenn das Kreuzprodukt ihrer beiden Kanten > **0,01** ist [V, Messreihe T21b]. Punkte, die in keiner
   Gruppe Ecke sind, entfallen: von hinten, ersetzt durch den letzten Punkt [V Reihenfolge].
5. **Nahe Punkte weg** wie 1 [V].

- **Rest (Schritt 4) [H]:** Welcher von mehreren fast gleichwertigen Punkten bleibt, hängt an der f32-Rundung. Bitgleich:
  7479/7833 Basegame, 124/147 mapUS. Bei den übrigen weicht die Hülle im Median 1 mm ab, höchstens 4 cm (Punkte knapp
  über/unter der Schwelle). Margin und Massenwerte sind auch dort gleich.
- **Flache Hull** (Volumen 0): GE schreibt Margin `0.04 · 0.001`, Volumen 0, Schwerpunkt/Trägheit NaN, Vertices der
  unverkleinerten Hull [V tipCollisionShape]. Wird so übernommen.
- Fehlt ein `cm`, kocht der GE es beim Laden ohne Meldung in der Konsole und speichert es mit [V T21].
- Eigene `cm` (T21c) lädt der GE ohne Meldung. In der gespeicherten Datei stehen aber wieder seine eigenen Werte (392
  von 393 bitgleich zu seinem Ergebnis ohne Vorgabe) [V]: Er kocht neu, statt die Daten zu übernehmen. Abweichungen in
  Schritt 4 verschwinden also beim nächsten Speichern im GE.
