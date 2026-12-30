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

## T5_rotation_visibility
Erste Testmap, die mit dem Rust-Szenenmodell erzeugt wurde (`cargo run -p scene --example make_t5`). Zusätzlich zu mapUS
gibt es zwei Kopien des Sunflower-Silos (Silo bei Welt ca. x −886, z −550). **Nicht speichern** (`$data`-Pfade!).
1. `T5_rot_90_90_0` (45 m südlich des Silos, +Z): TransformGroup mit `rotation="90 90 0"`, Kind = Silo.
   Hypothese R = Rz·Ry·Rx → der Silo **liegt** und seine Spitze zeigt nach **Welt +X** (rote Achse im Gizmo).
   Bei umgekehrter Reihenfolge zeigt sie nach **+Z** (blaue Achse). Wohin zeigt die Spitze?
2. `T5_hiddenParent` (45 m nördlich, −Z): TransformGroup mit `visibility="false"`, Kind `T5_visibleChildOfHidden` ist sichtbar
   gesetzt. Ist der Silo im Viewport zu sehen?
3. Lädt die Map ohne neue Warnungen?
Ergebnis: ✅ lädt ohne Probleme. Silo liegt wie vorhergesagt (R = Rz·Ry·Rx bestätigt). Kind unter unsichtbarem
Eltern-Node ist unsichtbar → Sichtbarkeit vererbt sich.

## T6_clipDistance
Erzeugt mit `cargo run -p scene --example make_t6`. **Nicht speichern** (`$data`-Pfade!). Drei Silo-Kopien beim
Sunflower-Silo (Welt ca. x −886, z −550):
- 60 m östlich: Gruppe `T6_clipParent50` (`clipDistance="50"`) mit `T6_A_noOwnClip` (kein eigener Wert) und daneben
  (15 m weiter östlich) `T6_B_ownClip500` (eigener Wert 500).
- 60 m westlich: `T6_C_ownClip50` (eigener Wert 50, Gruppe ohne clipDistance) = Referenz, verschwindet sicher bei ~50 m.
Prüfen: Kamera nahe an die östlichen Silos, dann langsam > 60 m wegfliegen. Verschwindet A? Verschwindet B?
- beide weg → Gruppen-clipDistance gilt für den ganzen Teilbaum (Minimum)
- nur A weg → vererbt, eigener Wert überschreibt
- keiner weg → clipDistance wird nicht vererbt
Ergebnis: ✅ Gruppe 50, Kinder effektiv 1000000 (Standard ohne Attribut) bzw. 500 → clipDistance wird **nicht vererbt**.

## T7_materials (Vorschlag, noch nicht erzeugt)
Ziel: Material-Hypothesen aus `docs/format/i3d-scene.md` („Materialien“) im GE prüfen.
1. Material ohne `specularColor` und ohne Gloss Map öffnen: welche Glätte/Metalligkeit zeigt der GE-Material-Editor?
2. Glätte 0,7 / Metalligkeit 0,3 setzen und speichern → steht `specularColor="0.7 1 0.3"` in der i3d (G = 1)?
3. Bump Tiefe auf 1 zurücksetzen → verschwindet `bumpDepth`? Shading Rate 1x1 → verschwindet `shadingRate`?
4. Diffuse Map zuweisen (DDS wählen): schreibt GE `.dds` oder `.png` in `<File filename>`? Verschwindet `diffuseColor`?
5. Normal-Map-Richtung: Silo-Nahaufnahme im GE und in Better GE (OpenGL vs. „DirectX (Y−)“) vergleichen.

## T8_fields (Field Toolkit)
Erzeugt mit `cargo run --release -p scene --example make_t8` aus T3 (alle Pfade lokal → **Speichern ist sicher**,
`densityMap_ground.gdm` wieder Basegame-Original). Neues Feld **`fieldT8`** (letztes Kind von `gameplay/fields`,
Index 77 → Farmland 78) bei Welt ca. **x −576, z 448**: 7 Punkte, schräge Kanten, eine Einbuchtung und eine spitze Ecke,
0,24 ha. Von uns gemalt: GroundType 2 „Cultivated“ (9.756 px), farmlands = 78 (616 px), Clear Foliage über alle
FoliageMultiLayer (decoBush 321 px, decoFoliage/Wiese 6.869 px, Steine 161 px).
Prüfen:
1. Lädt die Map ohne Warnungen? Steht der Feld-Node in der Mitte des Polygons, und zeigt die Notiz „fieldT8 / 0.24 ha“?
2. Sichtprüfung: Im Feld kultivierter Boden, **keine** Steine, Büsche oder Wiese; außerhalb unverändert.
3. **Validieren** (erwartet: keine Fehler). Zwei Wege:
   - **GE 10.0.14, MapToolkit:** verlangt eine Mod-Map. T8 ist deshalb eine minimale Mod: `modDesc.xml`
     (`<map id="T8_fields" configFilename="mapUS.xml">`), `mapUS.xml` = Basegame-Kopie mit `<filename>mapUS.i3d</filename>`
     und `<fields filename="config/fields.xml"/>`, `config/fields.xml` = Basegame-Kopie. Das MapToolkit sucht die
     `modDesc.xml` bis 3 Ordner über der i3d; falls es sie nicht selbst findet: im Toolkit oben `modDesc` →
     `tests/T8_fields/modDesc.xml` wählen. Dann Tab Field → Feld auswählen → Validieren.
   - **Ausweichweg GE 10.0.11** (installiert): altes Skript `scripts/map/farmlandFields/fieldToolkit.lua` braucht keine
     Mod (nur Terrain-Node `terrain` + Feld-Wurzel). Validieren/Neu malen sind dort inhaltlich gleich (Boden Kanäle 0–3 = 2,
     Farmland = Kindindex + 1).
4. Rasterregel: Vor dem nächsten Schritt `data/densityMap_ground.gdm` und `data/infoLayer_farmlands.grle` kopieren
   (z. B. nach `T8_fields/ours/`). Dann im GE für das ausgewählte Feld **„Felder neu malen“** und **„Felder in Ackerland
   verwandeln“** ausführen (10.0.11: „Repaint Fields“ / „Repaint Fields to Farmland“ → „Selected Field“) und
   **speichern** → ich vergleiche pixelweise. Gleich = unsere Regel „Texelmitte im Polygon“
   stimmt; sonst sehe ich, an welchen Kanten GE mehr/weniger Pixel setzt.

Ergebnis (2026-12-09, 1. Lauf mit Mitte-Regel): Das neue GE-MapToolkit verlangt eine Mod-Map → T8 um `modDesc.xml`,
`mapUS.xml`, `config/fields.xml` ergänzt. GE-Validierung meldete „berührt Ackerland 255“. Der Nutzer hat danach
**alle** Felder im GE neu gemalt und in Ackerland verwandelt und gespeichert (Stand gesichert in
`tests/T8b_fields_ge_repaint`, **nicht neu erzeugen**). Auswertung über alle 78 Felder: GE rastert größer als die
Mitte-Regel; exakt passt „Texel-Quadrat schneidet das Polygon echt“, bei Info-Layern um ½ Texel vergrößert
(farmlands 1/340 000 px, Boden 6/5,1 Mio. px Abweichung) → `terrain::raster::polygon_ge`, siehe
`docs/format/terrain.md`. T8 mit der neuen Regel neu erzeugt (fieldT8: Boden 10 008 px,
Farmland 742 px = GE-Werte).
2. Lauf: ✅ GE-Validierung von fieldT8 ohne Meldung → Rasterregel im GE bestätigt.


## T9_groundDetail (Feldboden-Rendering)
Erzeugt mit `cargo run --release -p scene --example make_t9` aus T3 (alle Pfade lokal → **Speichern ist sicher**).
Auf `field5` (Mitte Welt ca. **x −486, z −868**) ein Raster 120 × 210 m in `densityMap_ground`:
- Zeilen von Süd (z −973) nach Nord, je 12 m, dazwischen 2 m Gras: **GroundType 1–15** (Stoppelbearbeitung, Gegrubbert,
  Saatbett, Gepflügt, Gewalztes Saatbett, Dämme, Gesät, Direktsaat, Gepflanzt, Dämme gesät, Walzenspuren, Erntereif,
  Erntereif andere, Gras, Gras gemäht).
- Spalten von West (x −546) nach Ost, je 12 m: **GroundAngle 0, 2, 4, 6** (Spray 0), danach **Spraytyp 1–6** bei Winkel 0
  (Dünger, Mist, Gülle, Kalk, Strohhäcksel, Maishäcksel).
Für die Kamera in Better GE `--camera -522,81.5,-937,180,-32` verwenden (gepflügte Zeile, Winkel 2/4).
Prüfen (GE und Better GE nebeneinander, gleiche Stelle):
1. Zeigt jede Zeile den erwarteten Boden (Name der Zeile = GroundType-Option)? → bestätigt die Zuordnung Wert → n-ter
   `CombinedOverlayLayer`.
2. Laufen die Furchen in den Winkelspalten gleich wie bei uns (Drehsinn, 0 = Richtung?) – Screenshot von oben.
3. Spray-Spalten: Farbe/Deckung wie bei uns? Gülle in den Senken stärker?
4. Wechsel 01/02-Variante: Sieht man im GE Flecken der zweiten Variante? Wie groß?
5. Rand zum Gras (2-m-Streifen): ähnlich ausgefranst?
6. Fernansicht (> 300 m): Farben der DistanceTextures ähnlich?
Ergebnis (2026-12-10): ✅ lädt, Reihenfolge wie erwartet (je Zeile 4 Richtungen, dann Fertilizer, Manure, Liquid Manure,
Lime, Straw Chopper, Maize Chopper). Laut Nutzer gibt es mehr Richtungen (22,5°-Schritte, Kanalzahl erhöhbar) – unser
Shader/Toolkit rechnet mit 2^Kanäle Stufen. Abweichung: im GE echte Höhe (Displacement), v. a. Ridge (Sown) → umgesetzt
(terrain.md „Feldboden“, Relief). Vergleichskamera Dämme: `--camera -526,74.8,-849,200,-28`.


## T10_splines (Spline-Kurvenform)
Erzeugt mit `cargo run -p scene --example make_t10` als **eigenständige Mini-Map** `tests/T10_splines/T10_splines.i3d`
(keine `$data`-Pfade → Speichern ist sicher). Vier Splines nebeneinander entlang X:
| Spline | CVs (lokal) | Better GE (dreifache End-CVs) | Alternative (gespiegelte Phantompunkte) |
|---|---|---|---|
| `T10_open3` (x 0) | (0,0,0) (20,0,80) (100,0,0) | 0.00 / 65.15 / 154.58 | 0.00 / 64.98 / 154.35 |
| `T10_open5` (x 150) | 5 CVs, Zickzack, Mitte 5 m hoch | 0.00 / 22.84 / 49.85 / 83.55 / 122.32 | 0.00 / 22.75 / 49.76 / 83.45 / 122.14 |
| `T10_closed4` (x 300) | Rechteck 60 × 40, geschlossen | 0.00 / 41.78 / 73.67 / 115.45, Länge 147.34 | (periodisch, keine Alternative) |
| `T10_linear3` (x 450) | linear | 0.00 / 50.00 / 110.00 | – |
Prüfen: Jede Spline im GE auswählen und die Zahlen an den roten Punkten ablesen (wie im Screenshot mit S/E).
1. Lädt die Map ohne Warnung? Liegen S und E an den End-CVs?
2. Welche Spalte passt bei `T10_open3`/`T10_open5`? → entscheidet die Randbedingung (`scene::spline`, [H]).
3. `T10_closed4`: Stimmen die Abstände (periodische B-Spline)?
4. Liegen die blauen Punkte im GE dort, wo die CVs stehen (bei `T10_open3` x 20 / z 80)?

Ergebnis (2026-12-12): GE zeigt open3 0.00 / 64.98 / 154.53 (vermutlich Zahlendreher von 154.35), open5 0.00 / 22.74 /
49.75 / 83.44 / 122.13, closed4 0.00 / 41.78 / 73.66 / 115.44, linear3 0.00 / 50.00 / 110.00 → ✅ **gespiegelte
Phantompunkte**. Die übrigen −0,01 erklärt GEs Längenmessung per Sehnenzug (29–36 Sehnen/Segment bei Rundung passen,
wir nehmen 32). Umgesetzt in `scene::spline`, Test `ep_distances_match_ge_t10`.
Nachtrag: 154.53 war ein Ablesefehler, GE zeigt 154.35 ✅. Roten Punkt ziehen: die anderen EPs bleiben liegen (wie bei uns,
3-Punkt-Spline). Geschlossene Spline (im GE vermutlich nicht anlegbar, wird aber angezeigt): S/E stehen am ersten/letzten
**CV**, keine Gesamtlänge. GE-gespeicherter Stand mit einer im GE eingefügten Spline: `tests/T10b_splines_ge_save` –
GE-Standard: Entity `splineGeometry`, CVs (1,0,0) (0,0,0) (−1,0,0), Node `castsShadows/receiveShadows/distanceBlending="false"`
(GE setzt castsShadows/receiveShadows auch bei unseren Splines beim Speichern auf false).

## T11_blender_material (Blender-Brücke: 4 Faces neues Material)
Erzeugt mit `cargo run -p bridge --example make_t11` aus `samples/vario700` (Kopie des Basegame-Vario 700) über die
Blender-Brücke: Rückpaket wie vom Add-on, in dem nur 4 Dreiecke des Merged Meshes `vario700_vis` (Hauptchassis, oben auf
der Haube, Mitte ca. x −0,15…0,08 / y 2,33 / z 1,01…1,15 im Fahrzeugraum) den neuen Slot `T11_hoodGreen` (Kopie des
Chassis-Materials, `colorScale 0.05 0.8 0.05`) bekommen. Dateien: `tests/T11_blender_material/vario700.i3d` + `.shapes`.
Texturen per `$data` aus dem Basegame → **im GE nicht speichern**, nur ansehen.
Änderungen gegenüber dem Original (per Test belegt, `crates/bridge/tests/vario.rs`): `<Material name="T11_hoodGreen"
materialId="77">`, `materialIds` von `vario700_vis` + `,77`, Shape 2 mit 17 statt 16 Subsets (neues Subset am Ende: 4
Dreiecke, 12 bitgenau kopierte Vertices); alle übrigen Vertices, Subsets, Shapes und XML-Zeilen unverändert.
Prüfen:
1. Lädt die i3d ohne Warnungen/Fehler in der Konsole (auch keine „Mesh Cooking“-Meldung für Shape 2)?
2. Sind genau die 4 Dreiecke oben auf der Haube grün, alles andere wie beim Original-Vario (Farbkonfiguration, Decals)?
3. Material-Editor: `T11_hoodGreen` mit vehicleShader und den Parametern des Chassis-Materials (colorScale grün)?
4. Bewegen sich Kabine/Achsen (Merged-Mesh-Teile) beim Verschieben ihrer Transform Groups wie beim Original?

Ergebnis (2026-12-14, Nutzertest im GE): ✅ Die Datei lädt ohne Fehler. Die grüne Fläche auf der Motorhaube und das
Material `T11_hoodGreen` sind vorhanden. Beim Ändern von `colorScale` auf Rot färbt sich die Fläche wie erwartet rot.
Am Merged Mesh sind dem Nutzer keine Probleme aufgefallen. Die Bewegungen von Kabine und Achsen wurden nicht einzeln
bestätigt.

## T12_rigid_body ✅
Kein Testordner nötig – im GE 10.0.14 in einer **neuen, leeren Szene** (nicht mapUS, keine `$data`-Pfade):
1. Erstellen → Würfel, Rigid Body an, nichts ändern, speichern als `tests/T12_rigid_body/a.i3d`.
   Prüft: schreibt GE `collisionFilterGroup`/`collisionFilterMask` bei `ff` (Hypothese: nein) und `static="true"`?
2. Zweiter Würfel: Typ Dynamic, Skalierung 2 1 1, Dichte 2 → Masse im Panel notieren (Better GE rechnet 4).
3. Dritter Würfel als Kind des ersten: Verbindung am ersten an, beim Kind Verbindungskind an (geht der Haken? was
   zeigt der Typ?). Preset „STATIC_OBJECT“ am ersten. Speichern als `b.i3d`.

Ergebnis (2026-12-23, GE 10.0.14, von Claude per Computersteuerung bedient):
1. `a.i3d`: GE schreibt `static="true"`, aber weder `collisionFilterGroup` noch `collisionFilterMask`. Die Anzeige ist
   dabei `ff`/`ff`, „fehlt = ff“ stimmt also. Alle Standardwerte im Tab stimmen mit Better GE überein.
2. Masse 4 wie berechnet. Der GE aktualisiert das Feld erst, wenn der Node neu ausgewählt wird.
3. **Static und Verbindung schließen sich aus:** „static shape 'cube' is marked COMPOUND. These are not compatible settings
   and may cause a crash; COMPOUND flag will be removed“. Der Haken ist nach dem Neuauswählen weg.
   „Verbindungskind“ blieb beim Kind gesperrt, auch unter einem dynamischen Compound (Kind Static, Kind Dynamic, Rigid
   Body aus und wieder an).
   STATIC_OBJECT = Gruppe `0x3e`, Maske `0xfffffbff`.
4. Zusatztest `c_input.i3d` (von Hand: je ein Compound mit `compoundChild` für dynamic/kinematic/static), vom GE geladen
   und als `c_ge.i3d` gespeichert: dynamic und kinematic bleiben erhalten, das Kind ohne Typ-Flag. Im Tab sind beim Kind
   Typ (zeigt „Static“) und Verbindungskind (an) gesperrt. Beim statischen Compound entfernt der GE schon beim Laden
   `compound` und `compoundChild`, das Kind bekommt `static="true"`.
   Die Masse des dynamischen Compounds zählt das Kind mit (2 statt 1).

## T13_terrain_brushes (Terrain-Pinsel: Höhe, Textur, Foliage, Info)
Erzeugt mit `cargo run --release -p scene --example make_t13` aus T3 (alle Pfade lokal → **Speichern ist sicher**,
`densityMap_ground.gdm` Basegame-Original). Gemalt über `scene::brush` (dieselben Aufrufe wie der Editor) um
**x −700, z −650** (vorher 74,61 m, Textur mudDark01):
- Hügel: Mitte +15 m (89,61 m), Radius 25 m, weich.
- Plateau 45 m östlich (x −655): harte Kante, Radius 10 m, auf 77,61 m (Ausgangshöhe + 3 m).
- Asphaltstreifen (CombinedLayer ASPHALT, asphalt01/02 fleckig gemischt) 35 m nördlich (z −615), x −730 … −670, 8 m breit.
- Weizen Zustand 5 im Kreis r = 8 m, 40 m südlich (z −690).
- farmlands = 250 im Kreis r = 6 m bei x −660, z −690 (im GE: Terrain Bearbeitung → Info → farmlands sichtbar machen).
Geschrieben: `dem.png`, `asphalt01/02_weight.png`, `mudDark01/02_weight.png`, `densityMap_fruits.gdm`, `infoLayer_farmlands.grle`.
Prüfen:
1. Lädt die Map ohne Warnungen? Hügel, Plateau mit Kante, Asphaltstreifen, Weizenkreis an den genannten Stellen?
2. Sieht der Asphalt-Übergang aus wie selbst im GE gemalter Asphalt (gleiches Dithering/Fleckenmuster)?
3. Im GE kurz nachmalen (z. B. Asphalt verlängern) und speichern → ich vergleiche dem.png/Weights/GDM pixelweise mit unseren.
Ergebnis: (2026-12-15, Nutzertest) ✅ „funktioniert soweit ohne Probleme“. Die Punkte wurden nicht einzeln bestätigt; der
pixelweise Vergleich nach einem GE-Speichern (Punkt 3) steht noch aus.

## T14_shader (Bildvergleich der übersetzten Shader)
Die Szenen liegen in `tests/T14_shader` (das Skript dazu ist nicht mehr im Repo). Jede i3d enthält die Kamera `persp`
(GE und Better GE öffnen damit dieselbe Ansicht), dieselbe Sonne und fünf Referenzkugeln ohne Custom-Shader: weiß matt,
grau matt, grau glänzend, rot, Chrom. Über sie lassen sich Helligkeit und Umgebungslicht angleichen, übrig bleiben
Unterschiede der Shader. Texturen und Shader per `$data` aus dem Basegame → **im GE nicht speichern**, nur ansehen.

| Datei | Inhalt | Worum es geht |
|---|---|---|
| `a_kugeln/T14a.i3d` | 30 Kugeln mit Basegame-Materialien, Namen in `beschriftung.txt` (zeilenweise von links oben) | jeder wichtige Shader einzeln, Parallax, Leuchten, Transparenz |
| `b_tieflader/T14b1.i3d`, `T14b2.i3d` | Mod-Tieflader Goldhofer, hinten und vorn | umgebauter FS22-Shader, Detail-Arrays |
| `c_molkerei/T14c1.i3d`, `T14c2.i3d` | Molkerei EU, zwei Seiten | Gebäude: Parallax, Moos/Dreck, leuchtende Fenster |
| `d_vario/T14d1.i3d`, `T14d2.i3d` | Fendt Vario 700, ganz und Kabine nah | Lack mit Klarlack, Glas, Decals |

Ablauf: i3d im GE öffnen, Kamera nicht bewegen, warten bis die Texturen scharf sind, Screenshot des GE-Fensters als
`tests/T14_shader/ge/<Name>.png` (z. B. `ge/T14b1.png`). Die Bilder aus Better GE liegen in `better_ge/`.
Auffälligkeiten notieren: Meldungen in der GE-Konsole, fehlende Teile.
Ergebnis (2026-12-16, Nutzertest, GE-Bilder in `ge/`): ✅ Alle sieben Szenen laden, Kamera deckungsgleich (`persp`-Drehung und
vertikales Sichtfeld 60° bestätigt). Lichtmodell und Farbmischung stimmen: weiße, graue und rote Referenzkugel 0,96–1,02 der
GE-Helligkeit, deckende Shader-Kugeln 0,88–1,01. Überblendete Kugeln sind wegen des anderen Hintergrunds (GE grau, wir
Himmel) nicht direkt vergleichbar. Abweichungen:

| Befund | Ursache | Sicherheit |
|---|---|---|
| Chrom, Tanks (T14c), Scheiben und Scheinwerfer spiegeln im GE Himmel und Wiese, bei uns nur einen Farbverlauf. Schattenseiten im GE grünlich, bei uns bläulich | GE beleuchtet mit der Umgebungskarte `shared/default_env.dds` (Cube 256², BC6H, 6 Mips), wir mit `sky_ambient` | Karte vorhanden, Bildinhalt passt |
| Tieflader: Riffelblech und Schmutzfänger bei uns weiß statt Metall, Gelb zu zitronig | Detail-Arrays mit 50 Ebenen, geladen wird nur die erste | belegt |
| Kugel 21 (`glowShader` additiv) bei uns weiß überstrahlt, im GE mit hellen Streifen | Ohne Diffuse Map kommt Alpha aus der Emissive Map (steht so in `baseShader.ogsfx`), wir nehmen 1 | Streifen im Alpha der Textur nachgemessen |
| Kugel 26 (Spiegel) im GE schwarz, bei uns Himmel | GE zeigt kein Spiegelbild, unsere Ersatzspiegelung entfällt | belegt |
| Relief bei uns härter (Kugeln 24, 29) | GE filtert stärker (Kantenglättung/Mip-Wahl) | Vermutung |

**Nach der Korrektur (2026-12-16, gleiche GE-Bilder):** Deckende Kugeln ohne Durchblick (Spiegel und Kugel 19 ausgenommen) liegen bei 0,93–1,05 der
GE-Helligkeit, die fünf Referenzkugeln bei 1,00–1,04.

| Befund | Lösung | Stand |
|---|---|---|
| Umgebung | `render::environment`: `default_env.dds` aus dem Spielordner, letzte Mip-Stufe = Streulicht, Stufen 0–4 = Spiegelung nach `getEnvMapMipFromRoughness`. Faltung der Stufe 2 trifft die kleinen Stufen auf 5–7 % | **verifiziert** |
| Zitroniges Gelb, 10–17 % zu hell | Nicht nur die Detail-Arrays: Der GE nutzt eine ACES-Kurve mit Farbmatrizen. Anpassung über 20 Kugeln: Variante nach Stephen Hill mit Belichtung 1,5 (`tonemap.wgsl`), mittlere Abweichung 6,7 von 255 statt 7,1 mit der einfachen ACES-Näherung; gesättigtes Orange und Gelb treffen deutlich besser. Andere Kurven (Reinhard, Hable, Exponential) liegen bei 10–17 | **verifiziert** an T14a, abgelöst durch die Filmkurve der Engine (unten) |
| Detail-Arrays | Alle Schichten geladen, jede auf eigenem Platz im Binding-Array | **verifiziert** an T14b |
| Kugel 21 | Alpha aus der Emissive Map, wenn keine Diffuse Map da ist | **verifiziert** |
| Kugel 29, schwarze Schattenseite | `specularColor="0 0 0"` nimmt im GE kein Umgebungslicht weg (sonst ist Y die Verdeckung). Danach 115/105/75 gegen 114/104/76 | **verifiziert** |
| Härteres Relief | Kein Fehler: Ab 2 Pixeln Strukturgröße sind die Kontraste fast gleich (1,0–1,15), nur das GE-Bild ist feiner weichgezeichnet | geklärt |
| Spiegel | Zeigen jetzt das Umgebungsbild. Im GE schwarz, Abweichung vom Nutzer gewünscht | Absicht |

**Zweite Runde (gleiche GE-Bilder, jetzt mit grauem Hintergrund wie im GE, 168/255):** Auch die durchsichtigen Kugeln sind
vergleichbar. Alle Kugeln außer dem Spiegel liegen bei 0,97–1,11 der GE-Helligkeit.

| Befund | Lösung | Stand |
|---|---|---|
| Molkereifenster: warmer Innenraum statt Spiegelung | `weatherRequiredMask="0x40"` (Nacht) ist am Tag nicht erfüllt: `instance.visibility` = 0, `glowShader` zeigt die Tagtextur. Gilt auch über Gruppen und Referenzen | **verifiziert** an T14c |
| Glas spiegelt zu schwach | Alpha ist überall vormultipliziert: Deckkraft schwächt nur das Streulicht. Decals und Placeables blenden die Spiegelung mit aus (`reflectingLightingScale = alpha`) | **verifiziert** an T14c, T14d |
| Ghost-Shader nur am Rand hell | Rückseiten doppelseitiger Shapes behalten die Normale der Vorderseite, `facing` ist dort 0. Die Gesamthelligkeit pulsiert mit der Zeit | **verifiziert**, Helligkeitsprofil von Kugel 30 |
| Innenseiten zu hell (Kugeln 10, 11, 19, 25) | Gleiche Ursache: umgedreht wird nur mit `DOUBLE_SIDED_FLIP_NORMALS` | **verifiziert** |

**Filmkurve der Engine (2026-12-30, gleiche GE-Bilder):** Die Rechenvorschrift ist bekannt, ihre fünf Werte sind an T14, T15 und mapUS
angepasst: Steigung 0,95, Fuß 0,44, Schulter 0,88, Schwarz 0, Weiß 0,24, Belichtung genau 1. Werte nur aus T14 verbessern auch T15 und
umgekehrt; Steigung und Fuß stimmen dabei überein, Schulter und Weiß nicht (0,15/0,30 aus T15) [H]. Mittlere Abweichung je Szene mit
Hill-Kurve → jetzt: T14a 29,1 → 28,1, T14b 13,9/14,3 → 12,7/12,9, T14c 9,2/8,2 → 7,5/7,1, T14d 18,1/9,7 → 16,4/8,0, T15 2,0/4,0/3,1 →
1,5/3,4/1,8, mapUS 16,5 → 16,0 (enthält überall Hintergrund und Fehlstellungen).

Offen: Die Belichtung ist an T14 gemessen, ein Vergleich einer ganzen Map mit Terrain steht aus. Nodes, deren Wetter- oder
Tagesbedingung nicht erfüllt ist, blendet Better GE nicht aus, sie leuchten nur nicht.

## T15 – Beleuchtung und lokale Schatten (fünf GE-Aufnahmen abgeglichen)

`cargo run --release -p scene --example make_t15` erzeugt fünf eigenständige Szenen in
`tests/T15_licht/`. Alle verwenden die Kamera `persp` bei (0, 6, 12), Rotation (−22°, 0°, 0°),
FOV 48°. Die Prüfkörper sind in allen Szenen gleich. Nur die Lichtquelle ändert sich.

| Szene | Prüfpunkte |
|---|---|
| 01_Sonne | Länge und Richtung des Pfeilerschattens, Kontakt der Kugel mit dem Boden |
| 02_Spot | Rand des Lichtkegels an Boden und Wand, Schatten unter der Kugel |
| 03_Punkt | Reichweite und Helligkeitsverlauf, Schatten auf Boden und Wand |
| 04_Streuung | Sichtbarkeit und Begrenzung des Lichtkegels vor der Wand |
| 05_IES | Ausrichtung und Form des synthetischen Profils `oval.ies` |

GE mit aktivierten weichen Schatten, ausgeblendetem Raster und leerer Auswahl verwenden.
Je Datei direkt nach dem Öffnen einen Screenshot mit komplettem Viewport aufnehmen und
unter `tests/T15_licht/ge/` als `01_Sonne.png` usw. ablegen. Kamera unverändert lassen.
Better-GE-Referenzen stehen neben den Szenen als `*-BetterGE.png`. Für unterschiedliche
Seitenverhältnisse zuerst die Höhe des Viewports angleichen, dann die Mitte ausrichten.
### Messung

`python research/compare_t15.py --check --html` prüft die neuen Bilder und erstellt
`tests/T15_licht/Vergleich.html`. Mit `--before` die alten Bilder aus `vorher/` messen.
Mittlere absolute Abweichung pro RGB-Kanal in 8-Bit-sRGB, gemeinsamer Bildausschnitt.
Die Bereiche enthalten auch Objektkanten. Die Messung belegt den Abgleich dieser Ansichten,
keine allgemeine Übereinstimmung mit der Engine.

| Szene | Gesamt vorher → jetzt | Bodenbereich vorher → jetzt |
|---|---:|---:|
| Sonne | 28,84 → 1,73 | 10,52 → 2,38 |
| Spot | 35,22 → 1,99 | 20,23 → 2,37 |
| Punkt | 31,74 → 2,27 | 14,69 → 2,65 |
| Streuung | 38,46 → 1,65 | 25,02 → 1,90 |
| IES | 71,29 → 3,42 | 80,21 → 4,10 |

**Beobachtet** wurden ein grauer Hintergrund (168 statt 57), hellere Bodenflächen,
weichere Spot-Schatten, keine langen Schlagschatten in 03 und kein deutlich sichtbarer
Streukegel in 04.
Die radiale Abschwächung in 03 passt bereits gut.

**Näherungen [H]** für die GE-Lichtvorschau sind ein weicher Übergang im Kosinus des
Spotwinkels, Himmelslichtkorrektur für Objektszenen und bei IES eine rotationssymmetrische
Auswertung der ersten Ebene mit relativer Intensität. Weitere Profile siehe T16.
Über Einstellungen → Grafik → Schatten → GE-Lichtvorschau lassen sich diese Anpassungen
abschalten. Lichtattribute in der I3D bleiben unverändert.

**Kontaktverschattung** verwendet die sichtbaren Tiefenwerte bei eingeschalteten Schatten.
Das Sonnenbild zeigt auch auf der Lichtseite einen Saum. Gemessen wird der mittlere
RGB-Unterschied zweier 12 × 4 Pixel großer Bodenflächen im Abstand von 24 Pixeln.
GE / Better GE liegen an der Wand bei 9,6 / 11,6, an der Stufe bei 14,5 / 13,6,
am Pfeiler bei 12,0 / 11,5 und an der Kugel bei 14,7 / 7,2. Verdeckte Flächen
fehlen im Tiefenbild. Für den direkten Vergleich vor dem neuen Renderdurchlauf
die bisherigen Better-GE-Bilder unter `ohne_kontakt/` sichern.

## T16 – Fünf FS25-Lichtprofile und Tageslicht auf mapUS

`python research/make_test16.py` erzeugt aus T3 und T15 einen neuen Ordner
`tests/T16_licht/`. Der Generator überschreibt keine vorhandenen Tests.
Die Szenen 01_workLight, 02_frontLight, 03_backLight, 04_highBeam, 05_turnLight
und mapUS im GE mit unveränderter Kamera `persp` öffnen. Nur den Viewport als
`ge/<Szenenname>.png` aufnehmen. Wegen der Basegame-Verweise die Map nicht speichern.
Bei den Lampen Lichtverteilung und Helligkeit prüfen, auf der Map Bodenkontakt und
Sonnenrichtung.

Die sechs GE-Aufnahmen vom 18.12.2026 sind nach Zeitstempel den Szenen 01 bis 05
und mapUS zugeordnet (23:35:01, :17, :23, :29, :35, :50). Die ursprünglichen
Better-GE-Aufnahmen liegen in `vorher/`. Mit `python research/compare_t16.py --check --html`
die Lampen prüfen und `Vergleich.html` erstellen. Die Map wird separat ausgewiesen.

| Szene | Mittlere RGB-Abweichung vorher → jetzt | Bodenbereich vorher → jetzt |
|---|---:|---:|
| workLight | 2,66 → 2,29 | 3,68 → 3,04 |
| frontLight | 3,11 → 2,48 | 4,20 → 3,19 |
| backLight | 9,52 → 3,20 | 15,39 → 4,07 |
| highBeam | 1,61 → 1,64 | 1,87 → 1,91 |
| turnLight | 9,71 → 3,21 | 15,60 → 4,08 |

Die GE-Vorschau normiert die erste Messebene separat und glättet sie mit einem
Gaußfilter (σ = 2°) auf 256 Winkelwerte. Die vollständige Richtungsverteilung
im erweiterten Modus bleibt unverändert. Weiche lokale Schatten verwenden in der
GE-Vorschau 32 zum Rand hin schwächer gewichtete Abtastungen.

Der Test misst zusätzlich die mittlere absolute zweite Differenz der Helligkeit
auf einem freien Bodenstreifen vor der Kugel (fünf Zeilen gemittelt, Schritt vier
Pixel). Alle fünf Verläufe sind dort ruhiger als im GE. Für highBeam steigt die
RGB-Abweichung dabei leicht. Der Test bewertet weder die ganze Szene noch Bewegung.

Auf mapUS war der Boden im Schatten bis 29.12.2026 zu dunkel und bläulich. Die an T15 gemessene Aufhellung nach oben
weisender Flächen gilt seitdem auch auf Karten: Schattenkante GE 52/51/47, vorher 37/36/30, jetzt 51/47/39; ganzes Bild
17,45 → 16,19. Offen sind die etwas zu dunkle Durchfahrt und abweichende Vegetation.
Für die Varianten `customParallax_terrainSampleVT` und `terrainSampleVT` des
`buildingShader.xml` meldet das Ladeprotokoll die Standardvorschau wegen fehlendem
`getTerrainWorldspaceNormal`. Welchen Anteil das an der Bildabweichung hat, ist offen.

## T17 – Selbst gekochte Kollisionsdaten (Nutzer: Editor ohne Fehler/Warnungen)

`cargo run --release -p scene --example make_t17` erzeugt `tests/T17_collision_cooking/`: mapUS, bei der alle
849 Kollisions-Attachments entfernt und von Better GE neu gekocht wurden (701 `tm`, 148 `cm`). Die `tm` sind
byte-identisch zu GE, die `cm` sind eigene Convex Hulls (124 von 147 verschiedenen bitgleich, Stand T21).
Wegen der Basegame-Verweise die Map **nicht speichern**.
1. Lädt die Map? Erscheinen Warnungen „Mesh Cooking“ oder andere Fehler in der Konsole (bitte kopieren)?
   Erwartung: keine „Mesh Cooking“-Warnung.
2. Kollisionen sichtbar machen (Debug-Ansicht für Kollisionen/Physik) und an einigen Stellen mit mapUS
   vergleichen: Tore (`gate*`), Zäune, Verkehrskegel, Fußball, Gebäude. Unterschiede?
3. Optional: Physiksimulation starten (falls im GE verfügbar) und prüfen, ob dynamische Objekte (Fußball,
   Verkehrskegel) normal liegen bleiben.

**Ergebnis (GE 10.0.14, 2026-12-24, `T17b_collision_cooking` mit der neuen `cm`-Regel):** ✅ Lädt in 21 s, keine Meldung zu
Kollision oder Mesh Cooking (`editor_log.txt`), nur zwei Foliage-Hinweise. Nicht gespeichert. Sichtvergleich und
Physiksimulation (2, 3) nicht gemacht.

## T18 – Minimod mit neuer Kollision (verifiziert in-game)

`cargo run --release -p scene --example make_t18` erzeugt `tests/T18_mod_collision/FS25_betterGE_gardenShed/`
(+ `.zip`, auch in den FS25-Mods-Ordner kopiert): Basegame-Gartenhütte `gardenShed01` als Placeable (Deko,
250 €), eigene Texturen lokal. Die Original-Kollision ist durch einen neuen Satteldach-Körper ersetzt
(16 Dreiecke, ohne Dachüberstand), Preset PLACEABLE_BUILDING (`0x1034` / `0xfffffbff`), `tm` von Better GE
gekocht. In Better GE geprüft: lädt ohne Warnungen, Kollision Static mit Preset PLACEABLE_BUILDING.
1. Mod aktivieren, Hütte im Shop (Dekoration) kaufen und platzieren. Fehler/Warnungen im `log.txt`?
2. Zu Fuß gegen die Wände laufen, auf das Dach springen: blockiert die Kollision? Ein Fahrzeug dagegen fahren.

**Ergebnis (Nutzer, in-game):** Mod lädt, keine Fehler und keine Warnungen im `log.txt`, die Hütte hat Kollision.
Damit ist **verifiziert**: Ein von Better GE gekochtes `tm` wird vom Spiel ohne Beanstandung verwendet.

## T19 – Foliage-Layer: neuer Typ, neue Density Map, Typ-Limit erhöht

`cargo run --release -p scene --example make_t19` erzeugt zwei Kopien von T3 (alle Terrain-Dateien lokal, Speichern im
Testordner ist erlaubt). Testfläche wie T13 beim gegrubberten Quadrat (Welt x −700, z −650), die Kreise liegen 40 m
südlich davon (z ≈ −690).

**T19a_foliage_add** – mit den Funktionen des Fensters „Foliage Layers“:
- `onion` als **31. FoliageType** in `densityMap_fruits` (6 Typ-Kanäle, jetzt 31 von 63). Kreis r = 8 m bei x −700:
  Zwiebel im Zustand 6 (`harvestReady`).
- **Neue Density Map** `data/densityMap_decoBushEU.gdm` (2048², 4 Kanäle, Einzeltyp) mit neuem `<FoliageMultiLayer>`
  und FoliageType `decoBushEU`. Kreis r = 10 m bei x −660: Wert 3 = `boxWoodLarge` (große Buchsbäume).
1. Lädt die Map ohne Fehler/Warnungen (Konsole kopieren)?
2. Stehen reife Zwiebeln bzw. große Buchsbäume in den beiden Kreisen?
3. Im Foliage-Malmodus: erscheinen `onion` und `decoBushEU` als auswählbare Typen? Ein paar Striche malen, speichern,
   erneut öffnen – bleibt alles da?

**T19b_foliage_limit** – `densityMap_fruits` von 6 auf **7 Typ-Kanäle** umgebaut (`numChannels="12"`,
`numTypeIndexChannels="7"`, `compressionChannels="7"`, max. 127 Typen), alle Pixel umgerechnet:
- Kreis r = 8 m bei x −720: Weizen (Typ 7) Zustand 8 = `harvestReady` (wie T4).
- Kreis r = 8 m bei x −680: Zwiebel (neu, Typ 31) `harvestReady`.
1. Lädt die Map ohne Fehler? Akzeptiert GE 12 Kanäle bei den Früchten?
2. Reifer Weizen und reife Zwiebeln in den Kreisen? Sieht die vorhandene Wiese/Deko-Foliage der Map aus wie in mapUS
   (Typindizes und Zustände blieben erhalten)?
3. Speichern im GE, dann prüfe ich, ob `densityMap_fruits.gdm` unverändert bleibt.

**Ergebnis (Nutzer, GE):** ✅ Beide Maps laden fehlerfrei. T19a: `decoBushEU` aus der neuen Density Map lässt sich im GE
malen. T19b: Kreise mit reifem Weizen und reifen Zwiebeln sind zu sehen, die Map mit 12 Kanälen / 7 Typ-Kanälen
funktioniert. Damit ist **verifiziert**: neuer FoliageType hinten angehängt, neue Einzeltyp-Density-Map und das
Umschreiben auf mehr Typ-Kanäle („Limit erhöhen“) nimmt der GE an.

## T20 – Road Toolkit (offen)

`cargo run --release -p scene --example make_t20` erzeugt `tests/T20_roads/` aus T3 (alle Terrain-Dateien lokal, Speichern im
Testordner ist erlaubt). Mitte bei Welt x −550, z −750: Hauptstraße mit Kurve, T-Kreuzung mit Abbiegestreifen, schräge
X-Kreuzung, Kreisverkehr mit Feldweg, Gehweg, Leitplanke, Verkehrsinsel, Leitpfosten (falls `dist/prefabs/` vorhanden).
1. Lädt die Map ohne Fehler und Warnungen (Konsole kopieren)?
2. Sehen Fahrbahn, Linien und Übergänge an den Kreuzungen aus wie in Better GE (Deckkraft der Ränder, Reihenfolge der
   Decals)?
3. In GE speichern und in Better GE öffnen: Zeigt das Road Toolkit noch alle Straßen (JSON-Attribute erhalten)?
4. Im Spiel: Fährt der Verkehr auf den neuen Straßen, biegt er ab und fährt er durch den Kreisel?
5. Im Spiel: Mit Bodentextur Beton/Asphalt unter der Straße entstehen keine Reifenspuren?

Ergebnis 1 (2026-12-23, GE 10.0.14): lädt ohne grobe Fehler, Attribute werden angezeigt. Beim Speichern schrieb der GE
die JSON-Anführungszeichen unmaskiert, die i3d war danach ungültiges XML → andere Schreibweise, Reparatur beim Laden.
Mesh und Projektion waren doppelt zu sehen → `nonRenderable`. Weiße Linien fehlerhaft → Material und UV korrigiert.

Ergebnis 2 (2026-12-23): Linien ohne Texturfehler. Gemeldet: Straße sinkt mit jedem Generieren tiefer, Leitplanken- und
Inseltexturen verzerrt, Loch bei einseitigem Rechtsabbieger, fehlender Rechtspfeil, Gehweg endet an Kreuzungen, Gruben und
Spitzen neben Kreuzungen. Alles behoben, in Better GE geprüft.

Ergebnis 3 (2026-12-23, GE): „soweit positiv“. Gemeldet: sichtbarer Schnitt zwischen Haupt- und Nebenstraße, offene
Randlinien und Sperrflächen, unschöne Pfeile → Kreuzung als eigenes Objekt mit durchgehenden Linien, neue Pfeile,
Zebrastreifen. Nachtest im GE offen, vor allem die drei Decal-Ebenen (Straße 1, Kreuzung 2, Linien 3).
`make_t20 --regenerate [map.i3d]` erneuert die Straßen einer vorhandenen Map.

## T21 – Vom GE gekochte Convex Hulls (GE 10.0.14, 2026-12-24)

`cargo run --release -p scene --example make_t21 -- [punktlisten.txt]` erzeugt dynamische Körper ohne `cm`. Im GE öffnen,
als `ge.i3d` im selben Ordner speichern, dann mit `dump_cm` (Crate `collision`) vergleichen.
- **T21_convex_cooking**: 603 Körper mit `cm`, Messreihen mit wachsendem Überstand und Kopien von Basegame-Körpern.
  Kopien kocht der GE bis auf 2 von 396 bitgleich zum Basegame. ✅
- **T21b_convex_threshold** (`--only`): 480 Prismen mit fein abgestufter Kante. Die Ecke entfällt bis zu einem
  Kreuzprodukt von 0,0099 und bleibt ab 0,0101. ✅ Grenze 0,01
- **T21c_own_cm**: `cooked.i3d` mit `cm` von Better GE lädt ohne Meldung in der Konsole ✅. Beim Speichern schreibt
  der GE seine eigenen Werte (392 von 393 bitgleich zu T21), er kocht also neu.

Regel und Trefferquoten: `docs/format/collision.md`.

## T22 – Minimod mit beweglichen Kollisionen (in-game geprüft)

`cargo run --release -p scene --example make_t22` erzeugt `tests/T22_mod_dynamic/FS25_betterGE_dynamicTest/`. Alle `tm`/`cm`
sind von Better GE gekocht. Vor dem Test nicht im GE speichern, er kocht sonst neu (T21c).
1. **Einzelner Sack** (Dynamic, neuer Quader): fällt, liegt ruhig, lässt sich schieben und umkippen?
2. **Doppelsack** (Verbindung): Der zweite Sack hat nur über sein Verbindungskind eine Kollision. Blockiert er, und bewegen
   sich beide als ein Stück? Schwerpunkt kommt aus dem `cm`, nicht aus der XML.
3. **Geräteschuppen** (Türen Kinematic, Trigger; `cm` bitgleich zum Basegame): Taste nur in der Nähe, Türen blockieren?
4. Fehler oder Warnungen zur Mod im `log.txt`?

Die Quader reichen bis zum Boden, Gabeln passen deshalb nicht unter die Säcke.

**Zwischenstand (Nutzer, in-game, 2026-12-24):** Mod lädt, alle drei i3d ohne Fehler oder Warnungen im `log.txt`, „passt
soweit“. Gemeldet: Die Säcke wirken deutlich leichter als die Standard-Kalkpalette. Die `cm` der Standardpalette kocht
Better GE bitgleich (6/6), am Kochen liegt es nicht. Das Spiel deckelt die Masse auf `maxMass` = 850 kg: Der Doppelsack
hatte dadurch nur die halbe Masse je Sack → 1700 kg, Füllung 2000 l je Sack. Der einzelne Sack hatte rechnerisch schon
dieselben 850 kg wie das Original, die Ursache dort ist offen (Kandidat: ein Quader bis zum Boden statt Körper + zwei
Kufen).

**Nachtest (Nutzer, in-game, 2026-12-24):** ✅ Beide Säcke passen jetzt. Vorher waren beide gleich stark zu leicht (flogen beim
Anfahren weit weg). Beim einzelnen Sack wurde nur die Füllung geändert (1000 → 2000 l). Der 850-kg-Deckel erklärt das
**nicht**: Nach `Vehicle:updateMass` (SDK-Skripte) wären beide Füllungen 850 kg schwer. Ursache ungeklärt [H: der Deckel
greift im Spiel anders als im SDK-Skript]. Kollisionsdaten blieben zwischen beiden Tests gleich.

## T23 – Debug-Ansichten (GE 10.0.14 gegen Better GE, 2026-12-24)

`python research/make_test23.py` erzeugt `tests/T23_debug/T23.i3d` (8 Zeilen × 12 Flächen, Belegung im Skriptkopf). Dazu die
Materialkugeln aus T14a. Better GE nimmt alle Ansichten per `--ui-script` auf (`view <Name>`, dann `shot`). Verglichen wurden
31 Ansichten des GE.

**Verifiziert** (Messwerte höchstens 3 Stufen auseinander, sofern nicht anders genannt):
- Der GE zeigt Debug-Farben linear → sRGB ohne Tonemapping. Ausnahmen mit Tonemapping: AO, SSAO, Diffuse, Specular, Indirect.
- Porosität ist ohne Shaderwert die Rauheit. Klarlack-Glätte ist ohne Klarlack 0,5. Nässe ist im GE überall 0.
- Mip Levels, Mesh LOD, Tiefe (Blickachse / 100 m), Vertex Color, Parallax, Custom 1/2 (Code hinter `DEBUG_SHOW_CUSTOM1/2`)
- Alpha-Überzeichnung: 9 Stufen, deckend zählt 1, jede durchsichtige Schicht 1 mehr. Quad Overdraw: Dreiecke je 2×2 Pixel.
- Light Grid: Rot = Lichter / 10. Shadow Casters: grün wirft Schatten, blau nicht.
- Shading Rate und Motion Vectors zeigen im Standbild das beleuchtete Bild.

**Bewusste Unterschiede:**
- Durchsichtige Flächen addiert der GE in einigen Ansichten, ohne sie abzudunkeln (sie leuchten). Better GE mischt normal.
- Light Grid zählt je Pixel statt je Kachel.
- ZPass-Überzeichnung hängt von der Zeichenreihenfolge ab. Better GE sortiert deckende Flächen nicht von vorn nach hinten.
- Shadow Casters: Farbton gleich, Helligkeit weicht mit der Beleuchtung ab (bis Faktor 2,5 auf der Schattenseite). Emissive
  Flächen behalten im GE ihre Farbe, bei uns nicht.
- Farben der Draw Calls sind in beiden Programmen zufällig.

**Nachmessung (T23, T14a, T3 und `T23_splits.i3d` mit fünf Schattenstufen):**
- Vertex Alpha und Albedo linear, Metalness roh: stimmt überein.
- Shadow Splits: beleuchtetes Bild mal Stufenfarbe. Rot, Gelb, Blau, Magenta gemessen, dahinter und bei
  `receiveShadows="false"` ungefärbt. Grün für die zweite Stufe ist [H], sie lag zwischen den Messpunkten. Better GE hat vier statt
  fünf Stufen mit eigenen Grenzen und färbt auch Flächen ohne Schattenempfang.
- Terrain Slopes färbt nur das Terrain, alles andere bleibt beleuchtet. Straßen-Decals sind im GE überdeckt, bei uns ausgeblendet.
  **Unterschied:** Ein laut Höhenlinien rund 7° geneigtes Feld zeigt der GE wie 28° (Normale etwa vierfach überhöht, Ursache
  offen). Better GE zeigt den echten Winkel: Rot = 45°.
- Mip Levels: Terrain und Gebäude gleich. Bäume in rund 200 m sind im GE magenta, bei uns rot (vermutlich Impostor-UVs, offen).

## T24 – Interpolation von `.i3d.anim` (offen)

`cargo run -p scene --example make_t24` erzeugt `tests/T24_animation/T24_animation.i3d`: Set „T24“, Clip „test“ (4 s), sechs
Würfel und Balken in einer Reihe (+X). Nicht im GE speichern. Clip im GE wählen, auf die Zeit stellen und die Werte des Nodes
ablesen (Attribute). Zeigt der GE dort nur die Ruhelage, zählt der Abstand im Viewport: Neben Würfel 1 und 2 liegt je eine
Platte auf y = 8.

| Node | Keys | Zeit | Wert | gleichmäßig | weich an jedem Key | Spline durch die Keys |
|---|---|---|---|---|---|---|
| `1_heben_ohne_bits` | y 0, 8, 8, 0 bei 0, 1, 3, 4 s | 0,25 s | y | 2,0 | 1,25 | anders |
| | | 2,0 s | y | 8,0 | 8,0 | über 8 (etwa 9 bis 9,3) |
| `2_heben_linear` | gleich, mit Linear-Bits | 0,25 / 2,0 s | y | 2,0 / 8,0 | 1,25 / 8,0 | wie oben |
| `6_drehen_0_90_90_0` | 0°, 90°, 90°, 0° bei 0, 1, 3, 4 s | 0,25 s | Winkel Y | 22,5° | 14,1° | anders |
| | | 2,0 s | Winkel Y | 90° | 90° | über 90° (etwa 101° bis 105°) |

| Node | Keys | Zeit | kurzer Weg | Euler-Winkel direkt |
|---|---|---|---|---|
| `3_drehen_-170_170` | −170° → 170° in 4 s | 1,0 s | −175° (geglättet −173°) | −85° (geglättet −117°) |
| `4_drehen_-170_170_linear` | gleich, mit Linear-Bits | 1,0 s | −175° | −85° |
| `5_drehen_0_360` | 0° → 360° in 4 s | 1,0 s | 0°, steht still | 90° (geglättet 56°) |

Alle Winkel um Y. Der GE kann denselben Winkel als X = 180°, Z = 180° mit anderem Y anzeigen, dann nach der Lage im Viewport
urteilen: Bei −175° liegt der Balken fast auf der X-Achse, bei −85° quer dazu.

Fragen: Gibt es einen Unterschied zwischen 1 und 2 (Wirkung der Linear-Bits)? Meldet das Log beim Laden etwas zur Animation?
Better GE zeigt überall „gleichmäßig“ und „kurzer Weg“. Das Ergebnis entscheidet die Hypothesen unter „Interpolation“ in
[i3d-anim.md](format/i3d-anim.md).

## T25 – Freeze Transformations (Gegenprobe ✅, Kollision offen)

`cargo run -p scene --example make_t25` erzeugt `tests/T25_freeze/T25_freeze.i3d`: sieben Paare nebeneinander (+X). In der Gruppe
`vorher` (hinten, z = 0) stehen die Originale, in `nachher` (vorn, z = 6) dieselben Objekte nach „Freeze Transformations“ mit
Drehung und Skalierung. Die Texturen liegen als Kopie im Testordner, `$data` kommt nicht vor.

| Paar | Prüft |
|---|---|
| `1_gedreht` | Drehung im Mesh, statische Kollision |
| `2_ungleich_skaliert` | gedreht und ungleich skaliert, Normalen und Helligkeit |
| `3_gespiegelt` | negative Skalierung, Vorderseiten außen |
| `4_mit_kind` | Kind bleibt an seinem Platz |
| `5a_instanz`, `5b_instanz` | zwei Objekte teilen sich danach ein Mesh |
| `6_dynamisch` | gekochte konvexe Hülle eines beweglichen Körpers |
| `7_spline` | Spline-Punkte |

Im GE prüfen:
1. Lädt die Map ohne Fehler im Log?
2. Sehen beide Reihen gleich aus (Form, Lage, Textur, Licht)? Fehlen vorn Flächen oder sind welche von innen zu sehen?
3. Stehen vorn Rotation 0/0/0 und Scale 1/1/1 in den Attributen, auch bei `4_mit_kind`? Sein Kind darf eigene Werte haben.
4. Kollisionsanzeige einschalten: Liegt die Kollision vorn genau auf dem Objekt wie hinten?
5. Gegenprobe: hinten `2_ungleich_skaliert` wählen, im GE selbst „Freeze Transformations“ mit Rotate und Scale ausführen und mit dem
   vorderen vergleichen. Danach nicht speichern.

**Ergebnis (Nutzer, 2026-12-25):** Gegenprobe (Punkt 5) bestanden. `2_ungleich_skaliert` sieht nach dem Freeze im GE aus wie das von
Better GE umgerechnete, im Attribute-Fenster unterscheidet sich nur die ID. Noch ohne Rückmeldung: Log beim Laden (1), die übrigen
Paare (2, 3) und die Kollisionsanzeige (4).

## T26 – Navigationsmesh (automatisch, GE 10.0.14, 2026-12-25)

Der GE läuft ohne Bedienung: `editor.exe szene.i3d -noVersionSelection -supressChangelog -runScriptCode "source('…')"`. Die Szene
muss als Erstes stehen, das Fenster darf nicht minimiert sein, und im Temp-Ordner fragt der GE nach. Gespeichert wird über den
Menübefehl als Fensternachricht. Die Einstellungen kommen aus einer Kopie (`-configXML`).

```
python research/navmesh/make_scene.py tests/T26_navmesh/full        # 15 Szenen × 17 Parametersätze
python research/navmesh/run_ge.py tests/T26_navmesh/full 50
cargo test -p navmesh --test ge -- --ignored --nocapture            # Vergleich
python research/navmesh/make_terrain.py tests/T26_navmesh/terrain   # Terrain mit Info-Layer
```

**Ergebnis:** 255/255 bitgleich ✅, Objekte und Terrain ebenso ✅ (`crates/scene/tests/navmesh_ge.rs`). Regeln:
[navmesh.md](format/navmesh.md).

**Rückweg:** Ein in Better GE erzeugtes und gespeichertes Navigationsmesh (22 Polygone) lädt der GE ohne Warnung und speichert
Vertices, Polygone und Kopfdaten unverändert ✅.

**Testmod:** `cargo run --release -p scene --example make_t26` erzeugt `tests/T26_navmesh/FS25_betterGE_navMeshTest/`:
zwei Schweineställe mit einem orangen Block in der Mitte der Rückwand und einem blauen in der Ecke (ohne Kollision).
1. **Navmesh 1** (Maske 2, nur Boden): Schweine laufen, auch durch die Blöcke hindurch?
2. **Navmesh 2** (Maske fe, Boden und Blöcke): Schweine laufen um die Blöcke herum?
3. Fehler oder Warnungen zur Mod im `log.txt`?

Selbst probieren: `navigationMesh_1.i3d` öffnen, Navigationsmesh auswählen, Vorlage „Schwein“, Maske setzen, „Aktualisieren“, speichern. Boden = Bit 1,
Mittelblock = Bit 2, Eckblock = Bit 3, also 2, 6, a oder e (oder `fe`). Mindestfläche 8 m², sonst entstehen je nach Wert Inseln auf den Blöcken.
Das Navigationsmesh muss der erste Node der Datei bleiben, das Spiel nimmt ihn über den Index 0.

**Ergebnis (Nutzer, in-game, 2026-12-25):** ✅ „passt soweit ingame“.

## T27 – Spline-Oberfläche und PP-Höhenmanipulator (GE 10.0.14, 2026-12-25)

Im GE angelegt, gespeichert und vermessen (`research/ge_create/`, `tests/T27_ge_create/`, `tests/T27_probe/`). Regeln:
[i3d-shapes.md](format/i3d-shapes.md) (Typ 7), [i3d-scene.md](format/i3d-scene.md) (Tab „Höhenmanipulator“).

```
cargo run --release -p scene --example make_t27
python research/navmesh/run_ge.py tests/T27_ge_create/better_ge 50
```

**Rückweg** (4 × 3-Oberfläche, Manipulator und Würfel aus Better GE, im GE geladen und gespeichert):
- alle 3185 Vertices der Oberfläche liegen gleich (< 0,01 mm) ✅, ihre Entity ist danach bytegleich ✅
- Manipulator mit allen Attributen erhalten ✅ (mit 8-Bit-PNG dagegen gelöscht)

**Offen:** Wo der GE eine mit Einfg neu eingefügte Reihe genau hinlegt.

## T28 – Prozedurale Platzierung (GE 10.0.14, 2026-12-25)

`tests/T28_procedural/procedural.i3d`: mapUS-Terrain ohne Gebäude, Bäume und Bewuchs, alle beschreibbaren Pfade lokal. Vier
Masken mit Regeln um x −700, z −650: Mischwald, Wiese, Sperrtest (vier Felder: frei, Textur, Foliage, Bäume gesperrt) und
eine Regel mit eigenem Python-Skript (`placementScripts/baumreihen.py`). Format:
[i3d-scene.md](format/i3d-scene.md) (Prozedurale Platzierung). Die Basegame-Regel `GEN_Roads` fehlt absichtlich, sie
schreibt PNGs ins Spiel.

```
cargo run --release -p scene --example make_t28
python research/navmesh/run_ge.py tests/T28_procedural/ge 60
```

**Rückweg** (im GE geladen und gespeichert, `ge/nav.i3d`):
- lädt ohne Fehler im Log, Masken, Typen, Objekte, Regeln und platzierte Bäume bleiben erhalten ✅
- eigene Attribute an `<Rule>` verwirft der GE, zusätzliche Skript-Argumente behält er ✅ → Better GE nutzt Argumente
- Regel mit Python-Verweis und leerer Objektliste bleibt erhalten ✅

**Offen (im GE anzusehen):**
1. Pinsel → „Prozedurale Platzierung“ → „Ausführen von Regeln“: füllt der GE Wald und Wiese mit denselben Arten?
2. Sperrtest-Felder (z −540, von x −760 nach −640): fehlen dort nacheinander nichts, Textur, Foliage, Bäume? Das bestätigt
   die Bits der Blockmaske.

## T29 – Kreuzungsbeläge (offen)

`cargo run --release -p scene --example make_t29` erzeugt `tests/T29_junctions/` aus T3, die Positionen stehen in der Ausgabe.
Neun Kreuzungen: Feldweg (Linie endet / läuft unter dem Dreck durch), dunkel und hell, schräg, neu gebaut mit Flicken auf der
alten Straße, Abbiegestreifen, fünf Arme, großer Radius, Kreisverkehr.
1. Lädt die Map ohne Fehler und Warnungen?
2. Stimmt die Reihenfolge der Decals (Ebenen 1–21): Dreck über den Linien, Flicken und Fugen über dem Asphalt?
3. Sind die Übergänge zwischen den Belägen so weich wie in Better GE, ohne Löcher und Kanten?
4. Im Spiel: Nutzt der Verkehr die Abbiegestreifen und bleibt er auf der Fahrbahn?

Ergebnis 1 (2026-12-28, GE 10.0.14): Belag und Dreck flimmerten, Linien lagen auf dem Dreck. Ursache: Der GE ordnet nach Höhe,
nicht nach `decalLayer`. Lagen gestaffelt, danach im GE fotografiert (`research/ge_shot.py`): Reihenfolge stimmt, keine Streifen ✅.
Offen: Fragen 1 (Konsole vollständig) und 4 (Spiel).

## T30 – AI-Verkehr im Kreis (offen, im Spiel)

`cargo run --release -p scene --example make_t30` erzeugt `tests/T30_traffic/FS25_betterGE_trafficTest/` (mapUS als Mod-Map, Verkehrs-
Splines des Basegames entfernt): Rundkurs 260 × 190 m, zwei Querstraßen, Kreisverkehr, vier Einmündungen mit Abbiegestreifen, 106
Splines ohne offenes Ende. Ordner in den Mod-Ordner kopieren, neue Karriere, der Start liegt neben dem Kreisverkehr. Im GE geladen: kein
Fehler im Log ✅.
1. Startet die Map, `log.txt` ohne Fehler zu Mod oder Verkehr?
2. Fahren Autos dauerhaft, ohne zu verschwinden oder sich zu stauen?
3. Nutzen sie Kreisverkehr und Abbiegestreifen, bleiben sie auf der Fahrbahn?

Erster Versuch im Spiel (28.12.2026): Laden bleibt bei 55 % stehen, letzte Logzeile ist das Laden der `mapUS.i3d`. Im GE nachgestellt
(`createTrafficSystem(xml, node, bool, bool, bool, int)` läuft dort): „dead-end found“, weil die **letzte Gruppe** unter dem
TrafficSystem-Node als Stellplätze gilt, egal wie sie heißt (sieben Umstellungen, jedes Mal fehlt genau die letzte Gruppe). Better GE hält
`parkedCars` jetzt am Ende ✅. Ob das auch der Grund für den Hänger war, ist offen [H]: Im GE hängt nichts. Die Map enthält deshalb
`loadLog.lua`, das jeden Ladeschritt als `betterGE> …` ins `log.txt` schreibt.

Zweiter Versuch (28.12.2026, `parkedCars` am Ende): hängt wieder. Das Log endet diesmal mitten im Nachladen der referenzierten i3d, vor
jedem Karten-Callback (`TrafficSystem.onCreate` lief nie). Die Stellplätze waren also nicht der Grund. Auffällig: Beide Versuche melden
`Missing terrain occluder cache`, vier erfolgreiche Kartenstarts am selben Tag nicht. Ob der fehlende Cache den Hänger auslöst, ist offen [H].

## T31 – Rundkurs in der Multifrucht-Vorlage (im Spiel geprüft)

`cargo run --release -p scene --example make_t30 -- <Vorlagenordner>` setzt denselben Rundkurs in eine Vorlage und schreibt
`tests/T31_trafficTemplate/FS25_betterGE_trafficTemplate/`. Vorlage: FS25_multiFruit_templateMaps_prefab (Wunsch des Nutzers, seine eigene
Map darauf läuft im Spiel). Das Gelände ist eben, die Straße ändert keine Höhe, die Caches der Vorlage bleiben gültig. Im GE geladen:
kein Fehler, `createTrafficSystem` ohne „dead-end“, Verkehr 15 s eingeschaltet ✅. Fragen wie bei T30.

**Ergebnis (Nutzer, in-game, 2026-12-28):** ✅ „funktioniert“: Map lädt, Verkehr läuft (12 Fahrzeuge aktiv). Der Hänger lag also nicht an
den Straßen; der fehlende Occluder-Cache von T30 bleibt der wahrscheinlichste Grund [H]. Wunsch: weitere Abbiegebögen bei großem
Eckradius. Umgesetzt: Verkehrs-Splines trennen sich am Anfang der Eckausrundung (höchstens 15 m vor der Wartelinie), der Bogen läuft
parallel zum Fahrbahnrand. Nachtest im Spiel offen.

## T32 – Better GE als letztes Programm im `<Export>` (offen)

Beim Speichern schreibt Better GE `<Export program="Better GE" version="0.9 Beta"/>`, ohne vorhandenen Eintrag bleibt die i3d, wie sie ist.
Im Basegame stehen dort GIANTS Editor 9.0.1 bis 10.0.14 und GIANTS Maya Exporter, 471 Fahrzeug-I3Ds haben keinen Eintrag, die
Lua-Skripte des Spiels lesen ihn nicht [V]. Dass GE und Spiel jeden Programmnamen annehmen, ist noch eine Hypothese [H].
`tests/T32_exportProgram/T32_exportProgram.i3d` (ein Würfel):
1. Öffnet der GIANTS Editor die Datei ohne Fehler oder Warnung im Log?
2. Lädt ein mit Better GE gespeichertes Fahrzeug oder Gebäude im Spiel ohne neue Zeile im `log.txt`?
