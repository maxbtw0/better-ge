# Placeable Toolkit

Fenster → Gebäude → **Placeable Toolkit** (`crates/app/src/panels/placeable_toolkit.rs`). Logik in `scene::placeable`
(`crates/scene/src/placeable/`), Areas im Viewport: `crates/app/src/placeable_overlay.rs`. Format: `docs/format/placeable-xml.md`.

## Entscheidungen (mit dem Nutzer, 2026-12-19)

- **Gebäude-XML** oben im Fenster. Automatische Suche beim ersten Öffnen des Fensters:
  1. XML im Ordner der i3d, deren `<base><filename>` auf diese i3d zeigt,
  2. XML im Ordner mit (fast) gleichem Namen (Levenshtein ≥ 0,75 oder ein Name enthält den anderen, ab vier Zeichen),
  3. `modDesc.xml` → `storeItem` → XML mit Verweis auf die i3d.
  Nichts gefunden: Feld bleibt leer, der Nutzer wählt („Wählen…“) oder legt eine neue XML an („Neu…“).
- **Speichern mit Strg+S** zusammen mit der i3d. XML-Änderungen liegen im gemeinsamen Undo-Verlauf (ganze
  XML-Snapshots pro Schritt, die Dateien sind klein). Ein Schritt kann i3d und XML zugleich ändern (Area anlegen,
  Keyframe setzen + Node zurücksetzen).
- **i3dMappings automatisch**: Beim Laden wird jede Mapping-ID einmal auf ihren Node aufgelöst. Beim Speichern
  werden alle Indexpfade aus diesen Nodes neu berechnet, Umsortieren im Scenegraph bricht die XML also nicht.
  Neue Verweise bekommen den Node-Namen als ID (bei Kollision `_2`, `_3`, …). Verwaiste Mappings → Warnung im Log.
- **Areas**: übergeordnete Gruppe wählen → „+“ beim Flächentyp. Hat die Gruppe (oder ein Kind mit „start“ im Namen)
  passende Width/Height- bzw. End-Kinder, werden diese eingetragen; sonst werden `<prefix>Start01` mit Kindern
  `…Width01`/`…Height01` (bzw. `…End01`) angelegt, Größe aus der Bounding-Sphere des Gebäudes. Im Viewport als
  farbige Fläche/Quader; anpassen per Gizmo an den TGs.
- **Animated Objects**: „Neues Animated Object“ aus dem gewählten Node (saveId = Name, Dauer 2 s, Steuerung
  Tür öffnen/schließen). Teil auswählen → „Keyframe bei x % setzen“ nimmt Rotation/Translation auf (Sichtbarkeit
  optional). Danach steht der Node wieder auf **t = 0**, die i3d bleibt also im Ausgangszustand. Nach dem
  Keyframe bei 0 % springt der Zeit-Cursor auf 100 %. Konstante Kanäle werden entfernt (dann gilt der i3d-Wert,
  wie im Basegame). Zeitachse: **Dauer fest in Sekunden, Keyframes in % der Dauer** (wie in der XML).
- **Abspielen**: Öffnen/Schließen/Scrubben auf der Zeitleiste. Die Vorschau überschreibt nur die abgeleiteten
  Matrizen im Scenegraph (`MapDocument::set_preview_pose`), nie die i3d. Speichern, Undo, Kopieren und das
  Attribut-Fenster sehen den gespeicherten Zustand. Gizmo-Ziehen beendet die Vorschau.
- **Trigger** (2026-12-19, Wunsch des Nutzers): alle Trigger der XML nach Art (Tür/Tor, Befüllen, Abladen,
  Spieler, Licht, Tiere, Sonstige), Trigger-Shapes ohne XML-Eintrag und FS25-Trigger-Marker als Boxen bzw.
  Symbole im Viewport, je Art ein-/ausblendbar.
- **Trigger-Symbole (Marker)** (2026-12-19): eigener Abschnitt. Node auswählen, Symbol aus den 16 Basegame-Markern
  wählen (Liste mit Icon-Vorschau) → `<triggerMarkers><triggerMarker node filename>`; vorhandene umstellen oder
  entfernen. Im Viewport als Billboard aus dem echten Icon-Atlas (Größe/Höhe/UV aus der Marker-i3d, additiv wie der
  glowShader, ohne Pulsieren), per Schalter an/aus (`crates/app/src/marker_icons.rs`).
- **Füllstände**: Schieberegler 0–100 % pro `fillPlane`/`foodPlane`/`strawPlane`/`waterPlane` (Y zwischen minY und
  maxY, `changeVisibility`), `simpleFillplane` nur an/aus.
- **Beispielhaufen** (2026-12-27, Wunsch des Nutzers): `dynamicFillPlane`, `dynamicFoodPlane` und `fillVolume` mit
  Schieberegler und FillType-Auswahl (Texturen aus `maps_fillTypes.xml`). Form: `scene::placeable::heap`, Darstellung
  über den Slot des unsichtbaren Volumens: `crates/app/src/heap_preview.rs`.

## Offen

- **GE-/Spieltest**: Tor mit dem Toolkit animieren und im Spiel öffnen (Testmod analog T18). Prüfen:
  Interpolation, Sichtbarkeits-Keyframes, Füllebenen-Höhe. Keyframe-Zeiten > 1 werden auf den größten
  Keyframe skaliert (Bavarian Cowshed Door05/06, Bugmeldung 2026-12-19).
- Lichter: Lichtergruppen (`<lights><group>`), `sharedLight`, `realLights` an/aus schalten.
- Sounds im Editor anhören (Templates liegen im verschlüsselten `dataS.gar`, Liste der Namen aus dem Basegame).
- AI-Obstacles (`<ai><obstacles>` mit `animatedObject index`), Hotspots.
- Marker: Pulsieren und Punktlicht der Marker-i3d, Klick auf das Symbol im Viewport wählt den Node.
- Beispielhaufen mit dem Spiel vergleichen (Form, Vorgaben ohne `maxDelta`/`maxAllowedHeapAngle`).
- Nicht-ASCII-Zeichen: Placeable-XMLs sind UTF-8, `i3dxml` arbeitet in Latin-1. Bestehende Bytes bleiben exakt
  erhalten, neu geschriebene Werte mit Umlauten würden aber als Latin-1 kodiert. IDs sind bisher ASCII.
