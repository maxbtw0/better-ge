# Plan: Field Toolkit (eigenes Fenster)

Stand 2026-12-09. Status: **umgesetzt** (F1–F5 + Fenster/Overlay/Zeichenmodus/Startfrucht), GE-Test T8 ✅,
Feldboden-Rendering (F6) offen. Vorbild: GE-Skript `fieldToolkit.lua` (10.0.0–10.0.11,
`scripts/map/farmlandFields/`) bzw. dessen Nachfolger, das Plugin `MapToolkitField.lua` (seit 10.0.12 im MapToolkit,
gelesen in 10.0.14). Im GE ist es ein Lua-Skript, bei uns ein **eigenes Fenster** (Titel „Field Toolkit“, Menü
Fenster → Field Toolkit, ein normaler Tab: andocken oder herausziehen wie jedes andere Fenster). Weitere Funde aus dem GE-Ordner:
`docs/reference/ge-programmordner.md`.

## Vorgaben des Nutzers
- Eigenes Fenster statt Skript.
- **„Clear Foliage“ entfernt alle FoliageMultiLayer**, also auch Steine, Büsche, Unkraut usw., nicht nur Früchte
  (GE 10.0.14 nimmt Steine ausdrücklich aus, siehe unten).
- **Zeichenmodus**: Punkte per Klick setzen, der Feld-Node kommt **automatisch in die Mitte** (Polylabel auf dem Terrain).
- **Startfrucht bearbeitbar** (fields.xml); Standard: **keine** Startfrucht (kein `<field>`-Eintrag).

## Umsetzung (Stand)
| Teil | Code | Tests |
|---|---|---|
| Feldmodell, Indexpfade, Notiz-Text | `crates/scene/src/fields/mod.rs` | mapUS: 77 Felder, Notiz-Texte 77/77, Label im Polygon |
| Geometrie (Fläche, Polylabel, VW, Ear Clipping, Sicherheitsrand, Leserichtung) | `fields/geom.rs` | Unit-Tests |
| Szenen-Aktionen (Erstellen, Pivot Mitte/Punkt 1, Ausrichten, Umbenennen, Vereinfachen, Punkt einfügen, Notizen, Attribute) | `fields/edit.rs` | je Aktion ein Undo-Schritt, Undo byte-identisch |
| Data Planes (GDM/GRLE laden, bearbeiten, Undo, speichern) | `crates/scene/src/planes.rs`, `document.rs` | `tests/fields.rs` (Mini-Map: Malen, Undo/Redo, Speichern/Neuladen, Schreibschutz) |
| Rasterung | `crates/terrain/src/raster.rs` | Quadrat exakt, Dreieck ≈ Fläche, Kartenrand |
| Malen, Clear Foliage (alle Multi-Layer), Farmland, Sortieren mit Remap, Umbenennen nach Farmland, Validierung | `fields/paint.rs` | Mini-Map + mapUS-Validierung |
| fields.xml (Startfrucht) | `fields/config.rs` | Roundtrip byte-identisch, Setzen/Entfernen, Früchte aus mapUS |
| Fenster | `crates/app/src/panels/field_toolkit.rs`, Tab `FieldToolkit`, Menü **Fenster** (normaler Dock-Tab, nicht in den Presets) | UI-Smoke-Test |
| Overlay + Zeichenmodus | `crates/app/src/field_overlay.rs`, Einbindung `panels/viewport.rs` | Zeichnen per Klick → Feld, Node in der Mitte, ein Undo-Schritt |
| Foliage nach dem Malen | `render::foliage::FoliageField::update_density` (betroffene Zellen neu) | `density_update_regenerates_only_touched_cells` |

Bedienung: Fenster → Field Toolkit. Aufbau in einklappbaren Abschnitten: Felder (Tabelle + „Aktionen gelten für Auswahl/alle“), Neues Feld, Form & Punkte, Namen & Reihenfolge, Karte bemalen, Startfrucht & Missionen, Prüfen, Anzeige; je Abschnitt links Beschriftung, rechts Knöpfe; oben fest Übersicht und letzte Meldung. Aktionen wirken auf „ausgewählte Felder“ (Feld-Node oder irgendein Kind davon ausgewählt)
oder „alle Felder“. Zeichnen: Linksklick setzt Punkte, Doppelklick/Enter schließt, Rücktaste löscht den letzten, Esc bricht
ab. Gemalte Density Maps und die fields.xml werden mit Strg+S geschrieben; liegen sie im Basegame (`$data`), wird das
Speichern verweigert (Dateien lokal kopieren, `<File>` umstellen – wie in T3/T8). Das Overlay ist nur bei offenem Toolkit
sichtbar (wie das GE-Debug-Rendering). Im Overlay wählt ein Klick auf einen Polygonpunkt (8 px Fangradius) den Punkt-Node
(dann mit dem Gizmo verschieben), ein Klick auf das Feld-Label den Feld-Node; der Scenegraph klappt dorthin auf.

Funde bei der Umsetzung:
- **Rasterregel [V, GE-Test T8]**: GE setzt ein Texel, wenn sein Quadrat das Polygon echt schneidet; bei Info-Layern
  (farmlands) ist das Quadrat je Seite um ½ Texel vergrößert. Abweichung über alle 78 mapUS-Felder: 1 bzw. 6 Pixel.
  Die zuerst angenommene Mitte-Regel war zu klein (GE-Validierung: „berührt Ackerland 255“).
- **mapUS-Validierung [V]**: kein Feld berührt ein fremdes Farmland (Rasterregel „Texelmitte“ passt), 50 Feld-Nodes liegen
  außerhalb ihres Polygons (Info), 5 Felder mit zu dichten Punkten. **Feldnummer ≠ Farmland-ID** im Basegame (field1 liegt
  auf Farmland 19) – die GE-Namenskonvention `fieldNN = Farmland` ist also keine Pflicht (nur Hinweis).
- `field_set()` auf mapUS 0,9 ms; die Validierung aller Felder 5 ms.
- Fruchtnamen = `<fruitType name>` der Foliage-XMLs (groß), Wachstumszustände = `foliageState`-Namen (groß) [H, passt zu
  mapUS-fields.xml: `HARVESTREADY`, `HARVESTED`]. `fieldId` = Position unter der Wurzel + 1 [H].
- Die fields.xml wird über die Map-XML gefunden (XML mit `<map>` und `<fields filename>` im i3d-Ordner oder bis zwei Ebenen
  darüber; relative Pfade ab dem Ordner mit `modDesc.xml`), sonst per „fields.xml wählen…“.

## Datenmodell im i3d (so erwartet es GE, so speichern wir es) [V mapUS + Skript]
```
<TransformGroup name="fields">                       UserAttribute onCreate (scriptCallback) = "FieldUtil.onCreate"
  <TransformGroup name="field01" translation=…>      UserAttributes: polygonIndex (string) = "0",
    <TransformGroup name="polygonPoints">              nameIndicatorIndex = "1", teleportIndicatorIndex = "2",
      <TransformGroup name="point1" translation=…/>    angle (int, mapUS: float), missionAllowed (bool, true),
      …                                                missionOnlyGrass (bool, false)
    <TransformGroup name="nameIndicator">
      <Note text="field01&#xA;2.49 ha" fixedSize="true" color="4278190080" visibility="false"/>
    <TransformGroup name="teleportIndicator"/>
```
- **Feld-Wurzel** = erster Node (Tiefensuche) mit UserAttribute `onCreate = "FieldUtil.onCreate"`. GE legt ihn unter
  `gameplay` an, sonst unter der Scene-Wurzel.
- **Feld** = Node mit UserAttribute `polygonIndex`. Die Indexpfade sind **relativ zum Feld-Node**
  (`"0"`, `"1|2"`, GIANTS-Pfadsyntax ohne `>`). Ein beliebiger Kind-Node findet sein Feld, indem man so lange zum
  Parent geht, bis `polygonIndex` auftaucht.
- **Polygon** = Kinder von `polygonPoints` in Reihenfolge; nur x/z zählen, y = Terrainhöhe (nach „Ausrichten“).
- mapUS [V]: 77 Felder, 4–26 Punkte, keine Rotation/Skalierung. Ältere Felder heißen `fieldMapIndicator`, und es
  fehlt `teleportIndicator`: `teleportIndicatorIndex = "1"` zeigt dann auf denselben Node. Nicht „reparieren“.
- **Notiz-Text** [V Datei]: im i3d steht `text="field1&amp;#xA;2.49 ha"`, die GE schreibt den Zeilenumbruch also
  doppelt escaped. Beim Anlegen/Ändern genau so schreiben; unser Reader/Writer erhält das schon verlustfrei.
- **Fläche** [V]: Shoelace-Formel über x/z der Weltpositionen, `|Σ (x₂−x₁)(z₁+z₂)/2| / 10 000` ha. Das ergibt bei
  **allen 77 mapUS-Feldern exakt** den Notiz-Text (2 Nachkommastellen).
- Config: `mapUS.xml` → `<fields filename=…/fields.xml>` (Startzustand je `fieldId`: Frucht, Boden, Spritzung).
  Im GE gibt es nur „Datei öffnen“. Für uns ist das ein optionaler späterer Ausbau.

## Funktionen (GE 10.0.14) → unsere Umsetzung
Spalte „Ziel“: **S** = Szenen-Änderung (Commands, Undo), **D** = Density-/Info-Layer-Änderung, **R** = nur lesen/anzeigen.
Wo es zwei Knöpfe gibt („Ausgewähltes Feld“ / „Alle Felder“), bleibt das so. „Ausgewählt“ = Feld des ersten
ausgewählten Nodes.

| GE (de) | Ziel | Verhalten (GE) | Bei uns |
|---|---|---|---|
| Feld-Rootnode erstellen | S | `fields` unter `gameplay` + onCreate-Attribut, dann ein Feld | gleich |
| Feld erstellen | S | `field{n+1}`, Quadrat 30 × 30 m (0,0 / 30,0 / 30,30 / 0,30), Indikatoren, Note, Attribute, Auswahl | Quadrat **an der Kamera-Blickposition auf dem Terrain**, sonst gleich |
| Feld-Pivot anpassen | S | Feld-Node auf Punkt 1; Punkte bleiben in Welt-Lage, Indikatoren behalten Welt-x/z | gleich, 1 Undo-Schritt |
| Polygonpunkte am Gelände ausrichten | S | y jedes Punkts = Terrainhöhe | gleich (unsere Terrainhöhe = bilinear, terrain.md) |
| Polygonpunkte umbenennen | S | `point1…n` | gleich |
| Felder umbenennen | S | Name = `field%02d` der Farmland-ID am **Polygon-Label-Punkt**; Feld-Node außerhalb des Polygons → Warnung + Aktion „Node ins Polygon verschieben“; danach natürliche Sortierung der Kinder | gleich |
| Felder sortieren | S+D | Leserichtung: Zeilen nach minZ gruppieren (überlappende z-Ausdehnung = gleiche Zeile), in der Zeile nach x-Mitte; Umbenennen `field01…` + Umsortieren; **Farmland-IDs werden passend umnummeriert** (über eine temporäre Kopie) | gleich, Zeilenrichtung als Option |
| Felder neu malen | D | `terrainDetail`, Kanäle 0–3 (GroundType) im Polygon = 2 (cultivated); Winkel/Spray bleiben | gleich; Wert über die `<Option>`-Namen des DetailLayers wählbar (Standard „cultivated“) |
| Felder in Ackerland verwandeln | D | `farmlands`-InfoLayer im Polygon = **Kindindex + 1** (nicht der Name!) | gleich + Warnung, wenn Name und Index auseinanderlaufen |
| Felder löschen (Boden) | D | GroundType im Polygon = 0. Alte Version mit Knopf „Map“ setzte **ohne Polygon die ganze Karte** auf 0 | nur Polygon(e), kein Ganz-Karte-Knopf |
| Pflanzen entfernen | D | alle Data Planes außer `terrainDetail`, `terrainDetailHeight`, `terrainDisplacement`, `terrainDisplacementCustomFlag`, `stone` im Polygon auf 0 (Typindex-Modus ZERO) | **„Clear Foliage“: alle FoliageMultiLayer** (mapUS: groundFoliage/decoBush, fruits, weed, stones) im Polygon auf 0, alle Kanäle. Boden (DetailLayer) und InfoLayer bleiben. Im Log steht, welche Layer betroffen waren. |
| Polygonpunkte vereinfachen | S | Visvalingam-Whyatt, Flächenschwelle 5 m²; danach ausrichten und umbenennen. Beim Öffnen werden Felder mit einem Dreieck < 5 m² aus drei aufeinanderfolgenden Punkten als Warnung gelistet | gleich, Schwelle einstellbar, Warnliste im Fenster |
| Validieren | R | Farmland-ID am Label-Punkt; Fehler: zwei Felder auf derselben Farmland-ID, doppelte aufeinanderfolgende Punkte, **Pixel im Polygon mit anderer ID** (je ID gezählt, auch ID 0) | gleich, Ergebnisliste mit Klick → Node auswählen/fokussieren |
| Feldgröße: Gesamt / aktualisieren | R/S | Summe ha; Note-Text neu schreiben | gleich; Größe zusätzlich live in der Feldliste |
| Feldnotizen ein/aus | S | `visibility` aller Notes umschalten | Overlay statt Szenen-Änderung (siehe Darstellung), Notes in der Datei bleiben unverändert |
| Debug-Rendering | R | Polygon halbtransparent (Zufallsfarbe), Kanten + Punkte, **3-m-Sicherheitsrand** rot nach innen (Richtung aus dem Umlaufsinn), Punkte auf fremdem Farmland rot mit Text, „duplicate polygon vertex“ | Viewport-Overlay, Farbe je Feld deterministisch statt zufällig |
| Farmland-Rendering | R | Farmland-IDs als farbige Zellen (2 m) im Umkreis 100 m um die Kamera, Deckkraft 0,15, Farbe aus ID (`0,25 + (id·137 mod 256)/255·0,75` usw. mit 149/163) | gleich, aber als Terrain-Overlay-Textur über die ganze Karte |
| Convert old (nur 10.0.10) | S | alte FS22-Felder (`fieldDimensionIndex`, Rechteck-Tripel) → Polygon | später, nur bei Bedarf |

Polygon-Label-Punkt: GE nutzt `MathUtil.getPolygonLabel(vertices, 1)`. Der Name spricht für „polylabel“ (Pole of
Inaccessibility, Genauigkeit 1 m) [H]. Wir nehmen polylabel; Abweichungen fallen nur bei sehr schmalen Feldern auf.

Bewusst **nicht** übernommene GE-Eigenheiten: zufällige Debug-Farben, „Map“-Knopf zum Löschen der ganzen Karte,
`updateFieldSize(selectedNode)` übergibt den ausgewählten statt des Feld-Nodes, doppelte Info-Ausgabe beim Validieren.

## Fenster-Aufbau
- Kopf: Feld-Wurzel (Name, Knopf „Erstellen“, falls keine), Pfad der fields.xml.
- **Feldliste** (Tabelle): Name · ha · Punkte · Farmland-ID · Status-Symbol (ok/Warnung/Fehler). Klick = Auswahl im
  Scenegraph, Doppelklick = Fokus. Mehrfachauswahl → Aktionen wirken auf alle markierten Felder.
- Aktionsgruppen wie im GE (Erstellen · Geometrie · Namen/Sortierung · Malen · Prüfen · Anzeige), jeweils
  „Ausgewählte“ / „Alle“. Malende Aktionen (D) fragen bei „Alle“ einmal nach.
- Unten: Meldungsliste (Warnungen/Fehler mit Aktion, z. B. „Vereinfachen“, „Node ins Polygon verschieben“), die
  Meldungen gehen zusätzlich in die Konsole.

## Technische Bausteine
1. **`scene::fields`** (neu, nur lesen): `FieldSet::from_map(&MapDocument)` → Wurzel, Felder, Punkte (Welt-x/z),
   Indikatoren; relativer Indexpfad-Resolver (gibt es für Foliage schon als Variante mit `>`, wiederverwenden).
   Geometrie in `scene::fields::geom`: Fläche, Umlaufsinn, Punkt-in-Polygon, polylabel, Visvalingam-Whyatt,
   Doppelpunkte, Leserichtung.
2. **Polygon-Rasterung** (`terrain::raster`): welche Texel einer Karte mit N² Texeln auf `terrainSize` liegen im
   Polygon. Abbildung wie im GE-Skript `floor(N · (x + size/2) / size)` (Texel i deckt `[i, i+1)·size/N`, passt zu
   foliage.md). Regel „Texelmitte im Polygon (even-odd)“ [H] → per GE-Test pixelgenau prüfen (`DensityRoundingMode`
   ist offen). Gleiche Routine für GDM (2048²/4096²) und GRLE.
3. **Editierbare Terrain-Daten**: GDM/GRLE im Speicher halten (`terrain::Gdm`/`Grle` + `Grid`), Bitfeld-Schreiben
   über `set_bits(firstChannel, numChannels)`. Undo: je Aktion Schnappschuss der betroffenen 32²-Chunks (Rechteck um
   das Polygon). Speichern: geänderte Chunks über `GdmChunkCache::mark_dirty_rect` neu kodieren, unveränderte bleiben
   byte-identisch. Das schließt den ROADMAP-Punkt „Terrain speichern“ für Density-Maps. Basegame-Schreibschutz gilt auch hier.
4. **Commands**: Szenen-Teil über die vorhandenen `Command`s (CreateNode, SetTransform(s), Rename, MoveNode,
   SetAttribute, UserAttribute-API in `scene::attributes`), **eine Aktion = ein Undo-Eintrag** (mehrere Deltas in
   einem `history::Entry`, vor Umsetzung prüfen, ob das schon geht). Density-Teil als eigener Undo-Typ im selben
   Verlauf, damit „Felder sortieren“ (Namen + Farmland-Remap) ein einziger Schritt ist.
5. **Darstellung**: (a) Feld-Overlay im Viewport (Linien/Punkte/gefüllte Polygone auf Terrainhöhe + 0,1 m,
   Sicherheitsrand, Warnungen, Feldname + ha als Text am Label-Punkt). (b) Farmland-Overlay als Textur über das
   Terrain (GRLE → Farbe nach ID). (c) Nach D-Aktionen die betroffenen Foliage-Zellen neu erzeugen (der Renderer ist
   zellbasiert, also ein Invalidate-Rechteck). (d) **Abhängigkeit:** Feldboden (`OverlayLayer`/`groundDetail` aus
   `densityMap_ground`) wird noch nicht gerendert (terrain.md „Offen“). Ohne das sieht man „Felder neu malen“ nur
   über ein Debug-Overlay der GroundType-Werte. Empfehlung: einfache GroundType-Farbansicht zuerst, echte
   Overlay-Layer-Texturen danach.

## Reihenfolge
| Schritt | Inhalt | Prüfung |
|---|---|---|
| F1 | `scene::fields` + Geometrie | mapUS: 77 Felder, Flächen = Notiz-Texte (77/77, wie oben); polylabel liegt im Polygon; VW-Tests mit bekannten Polygonen |
| F2 | Fenster (Liste, Auswahl, Fokus, Größe, Validieren lesend) + Feld-/Farmland-Overlay | Validierung auf mapUS: Ergebnis mit GE-Toolkit vergleichen (Nutzer, Screenshot der GE-Meldungsliste) |
| F3 | Szenen-Aktionen (Erstellen, Pivot, Ausrichten, Umbenennen, Vereinfachen, Notizen) | Undo/Redo byte-identisch; Testmap, GE öffnet sie und das GE-Toolkit erkennt die Felder |
| F4 | Rasterung + editierbare GDM/GRLE + Speichern | Roundtrip unveränderter Karten bleibt byte-identisch; nur dirty Chunks ändern sich |
| F5 | Malende Aktionen: Boden neu malen/löschen, **Clear Foliage (alle Multi-Layer)**, Farmland malen, Sortieren mit Remap | GE-Test unten |
| F6 | GroundType-Ansicht bzw. Overlay-Layer-Rendering | Sichtvergleich mit GE |

## GE-Test (Vorschlag, nach F5): `tests/T?_fields`
1. Kopie von mapUS mit lokal umgebogenen `$data`-Pfaden (wie bei den bisherigen Speichertests).
2. In unserem Editor: neues Feld mit schrägen Kanten und einer spitzen Ecke anlegen, „Felder neu malen“,
   „Felder in Ackerland verwandeln“ und „Clear Foliage“ auf einem Feld mit Steinen/Büschen.
3. Nutzer öffnet die Map im GE: (a) GE-Toolkit „Validieren“ ohne Fehler, (b) GE malt dasselbe Feld selbst nach, beide
   GDM/GRLE werden pixelweise verglichen → klärt die Rasterregel, (c) Sichtprüfung: keine Steine/Büsche/Früchte im Feld,
   Boden kultiviert.

## Offen
- F6: Feldboden rendern (OverlayLayer/groundDetail aus densityMap_ground) – bis dahin sieht man „Felder neu malen“ nur im GE.
- Punkte im Viewport direkt ziehen/einfügen (Gizmo funktioniert schon auf den Punkt-Nodes; `insert_field_point` existiert
  im Backend, aber noch ohne UI).
- Undo für fields.xml-Änderungen (bisher nur Speichern/Nicht-Speichern).
