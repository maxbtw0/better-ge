# Architektur & Tech-Stack

Stand: 2026-12-08. **[E]** = entschieden · **[V]** = Vorschlag, noch zu bestätigen · **[?]** = offene Frage.

## Ziele
- Editor für GIANTS-Engine-Maps (FS25), funktional wie der GIANTS Editor (GE), erweitert nach eigenen Bedürfnissen.
- Verlustfreies Laden/Speichern aller Formate (siehe `docs/format/`), GE soll unsere Dateien nicht von seinen unterscheiden.
- Viewport: **stabile 60 FPS** bei vollständiger Szene. mapUS: 3.004 Meshes / 1,33 Mio. Dreiecke, 86.053 Shape-Instanzen
  = 33 Mio. Dreiecke, + 16.465 ReferenceNodes (467 Dateien: Bäume, Placeables), + Terrain 4096², + Foliage (Mio. Instanzen).
- Offene Skript-/Plugin-API.

## Backend [E: Rust]
Cargo-Workspace, Crates:
| Crate | Inhalt |
|---|---|
| `formats` | i3d.shapes, i3d-XML (verlustfrei + kanonisch), GDM, GRLE – Portierung von `research/`; Golden-Tests: Roundtrip byte-identisch gegen das gesamte Basegame |
| `scene` | Dokumentmodell (verlustfreie i3d = Wahrheit), Befehle, Undo/Redo, Auswahl |
| `assets` | `$data`-Auflösung (Basegame-Pfad), DDS/PNG, Foliage-/Shader-XMLs, Cache |
| `render` | Renderer (s. u.), abgeleitetes Render-Modell, inkrementell synchronisiert |
| `scripting` | Python-Einbettung, generierte Bindings |
| `app` | Fenster, Docking, Panels, Eingabe |

Erweiterbarkeit: Unverstandene Daten (Baum-Trailer Typ 4/5, Collision-Attachments, unbekannte XML-Tags/Attribute) werden
**roh durchgereicht**; Parser pro Entity-Typ/Version austauschbar, damit spätere Format-Erkenntnisse nur einen Parser ersetzen.
Python-Code in `research/` bleibt Referenz/Testorakel.

## Renderer [V: eigener Renderer auf wgpu (DX12/Vulkan)]
- GPU-driven: Instanzdaten in GPU-Puffern, Culling (Frustum + Hi-Z-Occlusion) und LOD-Auswahl im Compute-Shader,
  Zeichnen per (multi-)indirect draw → CPU-Kosten unabhängig von der Instanzzahl.
- Daten-eigene Sichtweiten nutzen: `clipDistance`, `lodDistance`, LOD-Gruppen, Foliage-`viewDistance`.
- Terrain: GPU-Tessellierung der Heightmap (Clipmap/Quadtree), Layer-Blending aus Weight-Maps.
- Foliage: GPU-Instanzgenerierung aus GDM im Kamera-Umkreis (wie GE).
- Materialien: zunächst PBR-Näherung; GIANTS-Shader (`$data/shaders/*.xml`) schrittweise nachbilden – größtes Risiko für
  „sieht aus wie im GE“.

## UI [E: Dark Mode, Docking wie GE] [V: egui + egui_dock]
Referenz-Layout: `docs/reference/giants-editor-layout.png`.
- **Alles sind andockbare Fenster** in einem Raster; jedes Fenster kann herausgezogen werden (eigenes OS-Fenster) und an
  anderer Stelle wieder angedockt werden. Eigene Workspaces speicherbar.
- **Workspace-Presets** je Tätigkeit (z. B. „Map“, „Fahrzeug“, …), umschaltbar.
- **Dark Mode** (schwarz), Icon-Library **Phosphor Icons**, später **Theme-Editor** in den Einstellungen.
- Erste Fenster (MVP): **Viewport, Scenegraph, Konsole, Attribute**.
  Danach u. a. Material Editing, Terrain-/Foliage-Pinsel (Höhe, Textur, Mesh, Foliage, Info, Prozedurale Platzierung).
- Später: eigene Fenster, die heute nur per XML-Bearbeitung mögliche Abläufe vereinfachen.
- Technik-Risiko: Herausziehen in echte OS-Fenster mit egui_dock + egui-Multi-Viewport → in Phase 1 als Spike prüfen.

## Kamera & Navigation [E]
- Viewport zeigt durch die **im Scenegraph ausgewählte Kamera**; Kameras können im Scenegraph erstellt werden.
- Ohne Kamera: temporäre Kamera `persp`. [?] siehe Fragen.
- Zwei umschaltbare Steuerungsschemata:
  - **GIANTS**: rechte Maustaste halten = Umsehen, Mausrad = in Blickrichtung bewegen, Navigationsgeschwindigkeit
    einstellbar (Statusleiste „Nav. Geschwindigkeit 30 +/-“).
  - **Blender**: mittlere Maustaste = Orbit, Shift+MMB = Pan, Mausrad = Zoom.

## Skript-API [E: Python]
- Alle Editor-Funktionen sind Befehle/Abfragen im Rust-Kern; UI und Skripte nutzen dieselben Befehle → alles skriptbar
  und undo-fähig. Bindings werden generiert (PyO3, eingebettetes CPython).
- Performance: rechenintensive Operationen (Malen auf 4096²-Karten, Massen-Node-Operationen) sind Batch-Befehle im
  Rust-Kern; Skripte orchestrieren nur (Blender-Prinzip). Bulk-Daten als Buffer (numpy-kompatibel).
- Konsole: Log-Ausgabe + Python-Eingabezeile (wie GE mit Lua).
- Alte GE-Lua-Skripte: nicht vorgesehen (evtl. später).
- Optional später: WASM-Plugins für sehr rechenintensive Erweiterungen.

## Offene Fragen [?]
- `persp`: In mapUS ist `<Camera name="persp">` gespeichert (GE aktualisiert beim Speichern Position/Rotation).
  Soll unser Editor das genauso machen (für Kompatibilität) oder `persp` wirklich nie speichern?
- GIANTS-Steuerung: auch WASD/QE bei gehaltener rechter Maustaste?
- Mehrere Viewports gleichzeitig (z. B. zweite Kamera) gewünscht?
