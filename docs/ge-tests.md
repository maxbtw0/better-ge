# GE-Testprotokoll

Testmaps liegen in `tests/<Name>/mapUS.i3d`. Im GIANTS Editor 10.x öffnen (File → Open), **nicht** speichern,
außer der Test sagt es ausdrücklich.

> ⚠️ **Achtung Speichern:** Die i3d verweist für Terrain/Density/Info-Layer auf `$data/maps/mapUS/data/...`.
> Speichern in GE schreibt diese Dateien **ins Basegame** (passiert bei T2: 112 Dateien). Bevor ein Test gespeichert
> wird, müssen die Terrain-Daten nach `samples/` kopiert und die Pfade in der Test-i3d auf relativ umgeschrieben sein.

## T1_seed0_tallSilo (entfernt)
Ändert: (a) Datei mit anderem Seed (0 statt 207) neu verschlüsselt, (b) Shape `sunflowerPaintedSiloLOD0Shape`
(shapeId 2781, Node `sunflowerPaintedSiloLOD0`) in Y doppelt so hoch, Normalen und Bounding Sphere angepasst.
Prüfen:
1. Lädt die Map ohne Fehler/Warnungen in der Konsole?
2. Silo: im Scenegraph `sunflowerPaintedSiloLOD0` suchen und fokussieren (F). Ist er doppelt so hoch?
   Beleuchtung normal? Aus der Ferne (LOD1) sollte er wieder normal hoch sein.
Ergebnis: ❌ Jede Shape-Referenz: Warnung „Shape with ID … replaced with empty transform group (not found)“
→ Datei nicht lesbar. Seed 0 kommt im Basegame nie vor (5059 Dateien, Seeds 1–255). Aufgeteilt in T1a/b/c.

## T1a_tallSilo_seed207
Originaler Seed, nur Silo (shapeId 2781) doppelt so hoch. Prüfen wie oben.
Ergebnis: ✅ lädt (nur 2 bekannte Basegame-Warnungen), Silo doppelt so hoch.

## T1b_unchanged_seed1
Inhalt unverändert, nur mit Seed 1 neu verschlüsselt. Lädt die Map fehlerfrei?
Ergebnis: ✅ lädt fehlerfrei.

## T1c_unchanged_seed0_plain
Hypothese: Seed 0 = „unverschlüsselt“. Payload im Klartext, Header-Seed 0. Lädt die Map?
Ergebnis: ✅ lädt fehlerfrei → Seed 0 = Klartext.

## T3_localTerrain_cultivatedSquare
Eigenständige Map: alle 112 `$data/maps/mapUS/data/…`-Pfade auf `data/…` umgeschrieben, Terrain-Daten lokal kopiert
→ **Speichern ist hier sicher.** Keine `.cache`-Dateien beigelegt.
Änderung: `data/densityMap_ground.gdm` mit unserem Encoder neu geschrieben, Quadrat 96×96 m um den Sunflower-Silo
(farm06, Welt ca. x −886, z −550) auf GroundType 2 „Cultivated“ gesetzt.
Prüfen:
1. Lädt die Map? Warnungen?
2. Ist um den Silo ein gegrubbertes Quadrat zu sehen?
3. Entstehen beim Laden `.cache`-Dateien im Ordner?
4. Speichern → ich vergleiche, ob GE die GDM/GRLE byte-identisch zu unserem Encoder schreibt.
Ergebnis: ✅ lädt fehlerfrei, gegrubbertes Quadrat sichtbar. Nach dem Speichern: alle 110 GDM/GRLE/PNG **byte-identisch** zu
unseren Dateien (inkl. unserer geänderten densityMap_ground.gdm) → GE-Encoder = unser Encoder. GE legt die 3 `.cache` beim Speichern an.
i3d: einzige Änderungen = `<File>`-Einträge neu sortiert (nach filename, Bytevergleich) + Kamera.

## T4_fruits_wheatAndSunflower
= T3 + `densityMap_fruits.gdm` geändert. Im gegrubberten Quadrat beim Sunflower-Silo:
westliche Hälfte Weizen (Typindex 7, State 8 = „harvest ready“), östliche Hälfte Sonnenblume (Typindex 13, State 7).
Prüfen: Lädt? Steht reifer Weizen bzw. Sonnenblumen dort? Wenn der Foliage-Paint-Modus Wert/State anzeigt: welcher State ist es?
Ergebnis: ✅ lädt fehlerfrei. Weizen „harvest ready“, Sonnenblume „greenBig2“ (= 7. foliageState in sunflower.xml).
Nach dem Speichern: densityMap_fruits.gdm byte-identisch zu unserer Version.

## T2_noCollisionAttachments
Ändert: bei allen 847 Shapes die vorgekochten Kollisionsdaten (`tm`/`cm`) entfernt (numAttachments = 0).
Prüfen:
1. Lädt die Map? Fehlermeldungen in der Konsole (bitte kopieren)?
2. Danach **Speichern** (nur in diesem Testordner!) → ich vergleiche, ob GE die Daten neu erzeugt hat.
Ergebnis: ✅ lädt. Pro Kollision Warnung „Mesh Cooking <Name>“ (teils „(scale …)“, weil Kollisionen Scale 1,1,1 haben sollen).
Nach dem Speichern: GE hat alle 847 Attachments neu erzeugt, gleiche Größe. 230 sind byte-identisch, 617 unterscheiden sich
nur in einzelnen Bytes im BVH-Teil von `tm` (Muster: Bytes im 8er-Raster → vermutlich uninitialisiertes Padding).
`cm` immer identisch, Mesh-Daten immer identisch. GE speichert mit neuem Zufalls-Seed (131) und in anderer Entity-Reihenfolge.
Folge: Cooking ist deterministisch; unser Editor kann zur Not ohne Cooking speichern, GE/Engine kocht nach (mit Warnung).
