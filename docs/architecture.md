# Architektur & Tech-Stack

Stand: 2026-12-08. **[E]** = entschieden · **[V]** = Vorschlag, noch zu bestätigen · **[?]** = offene Frage.

## Ziele
- Vollwertiger Ersatz für den GIANTS Editor (GE, FS25): I3Ds aller Art, also Maps, Fahrzeuge, Gebäude und andere Objekte.
  Funktional wie der GE, erweitert nach eigenen Bedürfnissen.
- Verlustfreies Laden/Speichern aller Formate (siehe `docs/format/`), GE soll unsere Dateien nicht von seinen unterscheiden.
- Viewport: **stabile 60 FPS** bei vollständiger Szene. mapUS: 3.004 Meshes / 1,33 Mio. Dreiecke, 86.053 Shape-Instanzen
  = 33 Mio. Dreiecke, + 16.465 ReferenceNodes (467 Dateien: Bäume, Placeables), + Terrain 4096², + Foliage (Mio. Instanzen).
- Offene Skript-/Plugin-API.

## Backend [E: Rust]
Cargo-Workspace, Crates:
| Crate | Inhalt |
|---|---|
| `shapes`/`i3dxml`/`terrain` (= „formats“) | i3d.shapes, i3d-XML (verlustfrei + kanonisch), GDM, GRLE – Portierung von `research/`; Golden-Tests: Roundtrip byte-identisch gegen das gesamte Basegame |
| `scene` | Dokumentmodell (verlustfreie i3d = Wahrheit), Befehle, Undo/Redo, Auswahl |
| `assets` | `$data`-Auflösung (Basegame-Pfad), DDS/PNG, Foliage-/Shader-XMLs, Cache |
| `render` | Renderer (s. u.), abgeleitetes Render-Modell, inkrementell synchronisiert |
| `scripting` | Python-Einbettung, generierte Bindings |
| `model_import` | Import von glTF/GLB, FBX und OBJ samt Texturen (`docs/format/model-import.md`) |
| `bridge` | Blender-Brücke: Austauschpaket, Mesh-Abgleich, eingebettetes Blender-Add-on (`docs/format/blender-bridge.md`) |
| `app` | Fenster, Docking, Panels, Eingabe |

Erweiterbarkeit: Unverstandene Daten (Baum-Trailer Typ 4/5, Collision-Attachments, unbekannte XML-Tags/Attribute) werden
**roh durchgereicht**; Parser pro Entity-Typ/Version austauschbar, damit spätere Format-Erkenntnisse nur einen Parser ersetzen.
Python-Code in `research/` bleibt Referenz/Testorakel.

## Renderer [E: eigener Renderer auf wgpu (DX12/Vulkan)]
- GPU-driven: Instanzdaten in GPU-Puffern, Culling (Frustum + Hi-Z-Occlusion) und LOD-Auswahl im Compute-Shader,
  Zeichnen per (multi-)indirect draw → CPU-Kosten unabhängig von der Instanzzahl.
- Daten-eigene Sichtweiten nutzen: `clipDistance`, `lodDistance`, LOD-Gruppen, Foliage-`viewDistance`.
- Terrain: GPU-Tessellierung der Heightmap (Clipmap/Quadtree), Layer-Blending aus Weight-Maps.
- Foliage: Instanzgenerierung aus GDM im Kamera-Umkreis (wie GE) – umgesetzt CPU-seitig pro 16-m-Zelle, inkrementell,
  deterministisch; siehe `docs/format/foliage.md` („Darstellung im Editor“).
- Materialien: zunächst PBR-Näherung; GIANTS-Shader (`$data/shaders/*.xml`) schrittweise nachbilden – größtes Risiko für
  „sieht aus wie im GE“.

### Texture Streaming (seit 2026-12-16)
- Texturen starten mit höchstens 128 px. `render::texture_demand` berechnet je Material die nötigen Texel pro UV-Einheit
  aus Entfernung, UV-Dichte der Meshes, clipDistance/LOD und Viewporthöhe (Ziel: ein Texel pro Pixel), verteilt über
  mehrere Frames. Die Blickrichtung zählt nicht, damit Umsehen nichts nachlädt.
- `app::texture_stream` wählt daraus die Mip-Stufen. Passt die Summe nicht ins Budget (Standard 4 GB), sinkt die Schärfe
  aller Texturen gemeinsam. Nachladen sofort, Verkleinern (GPU-Kopie) nach 5 s oder sobald der Platz gebraucht wird.
- Immer voll: Terrain-Layer und kleine Shader-Maps (≤ 512 px). Nicht gestreamt: PNG, DDS ohne Mips, Animationsdaten.
- Das Budget zählt nur Texturen. Geometrie, Decals, Schatten usw. (ca. 2,2 GB in T13) kommen dazu.
- T13, Startkamera: Texturen 4,9 → 0,56 GB, GPU gesamt 7,0 → 2,8 GB. Vorbild: Log des GE 10.0.14 (`Texture Streaming
  Memory Budget: 4294967296`, `Downgrade Delay: 5000`, `Target Texel-to-Pixel Ratio: 1.0`).

### Speicherverbrauch ohne Streaming (gemessen 2026-12-15, T13, RTX 3070 8 GB, Texturen max. 4096 px)
- GPU-Bedarf ca. 7,0 GB: Texturen 5,0, Vertices/Indizes 0,75, Terrain-Decals 0,6, Schatten 0,25, Instanzen 0,2.
  Mit max. 2048 px sind es ca. 5,4 GB.
- Reicht der VRAM nicht (z. B. GIANTS Editor parallel offen), lagert Windows GPU-Daten in den RAM aus. Sie zählen
  dann zum Arbeitssatz des Prozesses: im Versuch 3,4 → 8,4 GB, davon 6,7 GB „geteilter GPU-Speicher“.
- Kein Leck beim Neuladen: 11 Ladevorgänge ohne VRAM-Druck bleiben bei 3,1–3,6 GB Arbeitssatz, GPU-Belegung konstant.
- Nachmessen: `betterGE --bench 2 --reloads 10 map.i3d`.

### Bearbeiten großer Mengen (gemessen 2026-12-22, mapUS, RTX 3070)
- Ziehen von 14 / 1811 / 18618 Objekten: 56 / 41 / 23 FPS (Stillstand 60).
- Duplizieren, Löschen, Umhängen von 40 Objekten: Befehl ca. 2 ms, Frame danach ca. 10 ms.
- Nachmessen: `betterGE --no-vsync --bench 6 --bench-move 2000 map.i3d` bzw. `--bench 14 --bench-edit 40`.
- Mehrere Objekte immer in einem Aufruf ändern (`execute_all`, `create_nodes`, `insert_placed`, `set_world_matrices`,
  in Python `ge.setWorldMatrices`, `ge.duplicateTo`, `ge.delete(liste)`), nicht einzeln in einer Schleife.

## UI [E: Dark Mode, Docking wie GE, egui + egui_dock]
Referenz-Layout: `docs/reference/giants-editor-layout.png`.
- **Alles sind andockbare Fenster** in einem Raster; jedes Fenster kann herausgezogen werden (eigenes OS-Fenster) und an
  anderer Stelle wieder angedockt werden. Eigene Workspaces speicherbar.
  Umsetzung: Tab aus einem Fenster heraus ins Leere ziehen → neues OS-Fenster; auf ein anderes Fenster ziehen → dort
  angedockt (`crates/app/src/app/window_drag.rs`; egui_dock sieht nur sein eigenes Fenster). Das X eines OS-Fensters
  schließt es samt Inhalt; „Fenster“-Menü öffnet es an der zuletzt genutzten Stelle (angedockt oder frei) wieder.
- **Workspace-Presets** je Tätigkeit (z. B. „Map“, „Fahrzeug“, …), umschaltbar.
- **Dark Mode** (schwarz), Icon-Library **Phosphor Icons**, später **Theme-Editor** in den Einstellungen.
- Erste Fenster (MVP): **Viewport, Scenegraph, Log, Attribute**.
  Danach u. a. Material Editing, Terrain-/Foliage-Pinsel (Höhe, Textur, Mesh, Foliage, Info, Prozedurale Platzierung).
- Später: eigene Fenster, die heute nur per XML-Bearbeitung mögliche Abläufe vereinfachen.
- Technik-Risiko: Herausziehen in echte OS-Fenster mit egui_dock + egui-Multi-Viewport → in Phase 1 als Spike prüfen.

## Kamera & Navigation [E]
- Viewport zeigt durch die **im Scenegraph ausgewählte Kamera**; Kameras können im Scenegraph erstellt werden.
- Ohne Kamera: Kamera `persp`. [E] Wie GE: `persp` bleibt in der i3d und wird beim Speichern mit der aktuellen
  Editor-Kamera aktualisiert.
- Zwei umschaltbare Steuerungsschemata:
  - **GIANTS**: rechte Maustaste halten = Umsehen (+ WASD bewegen, Q/E runter/hoch), Mausrad = in Blickrichtung
    bewegen, Navigationsgeschwindigkeit einstellbar (Statusleiste „Nav. Geschwindigkeit 30 +/-“).
  - **Blender**: mittlere Maustaste = Orbit, Shift+MMB = Pan, Mausrad = Zoom.

## Skript-API [E: Python]
- Python-Skripte in Better GE verwenden `import betterGE as ge`. `ge.getSelected()` liefert die ausgewählten Nodes in Auswahlreihenfolge.
- Alle Editor-Funktionen sind Befehle/Abfragen im Rust-Kern; UI und Skripte nutzen dieselben Befehle → alles skriptbar
  und undo-fähig. Bindings werden generiert (PyO3, eingebettetes CPython).
- Performance: rechenintensive Operationen (Malen auf 4096²-Karten, Massen-Node-Operationen) sind Batch-Befehle im
  Rust-Kern; Skripte orchestrieren nur (Blender-Prinzip). Bulk-Daten als Buffer (numpy-kompatibel).
- Funktionsübersicht: Kopf von `crates/scripting/src/api.rs`, Umsetzung nach Themen unter `src/api/` (Gelände und Data Planes,
  Splines, Objekte und Eigenschaften, Materialien). `help(ge.sculptTerrain)` zeigt die Parameter in der Konsole.
  Ein Aufruf wie `ge.paintFoliage(name, punkte, radius)` ist ein Strich: viele Punkte in einem Aufruf übergeben.
- Das Log zeigt Editor-Meldungen. Unter **Fenster → Python-Konsole** öffnet sich eine eigene Sitzung mit `import betterGE as ge`. Enter führt die Eingabe aus, Umschalt+Enter fügt eine Zeile ein, Tab vervollständigt Namen und ↑/↓ durchsuchen den Verlauf. Jede erfolgreiche Eingabe mit Änderungen am Dokument bildet einen Undo-Schritt. Variablen bleiben auch beim Mapwechsel erhalten, Node-IDs müssen dann neu abgefragt werden.
- **Script Editor** (Fenster und Menü „Skripte“): `crates/app/src/panels/script_editor.rs`, Tipphilfen und Einfärbung in
  `script_editor/code.rs`. Syntaxprüfung und Vervollständigung laufen über das eingebettete Python
  (`crates/scripting/src/editor.py`), ohne den bearbeiteten Code auszuführen: importiert werden nur `betterGE` und die
  Standardbibliothek. Standardskripte sind nur lesbar und lassen sich als eigenes Skript kopieren.
- Skriptfenster (Gegenstück zu `UIWindow`/`UIButton` im GE): `win = ge.Window("Titel", width=…, onClose=…)`, darin
  `label`, `button(text, onClick)`, `textArea`, `textField`, `checkbox`, `number`, `choice`, `separator` sowie die
  Container `row()`, `column()`, `group(titel)` und `footer()` (Fußleiste, Buttons rechts; `button(..., primary=True)`
  = Hauptaktion). Aussehen wie die Editor-Dialoge (`dialog.rs`: Titelleiste, Esc schließt, Größe änderbar). Widgets: `getValue/setValue/setEnabled/setTooltip`. Das Fenster bleibt
  nach dem Skriptende offen; jeder Callback ist ein eigener Undo-Schritt (Name = Fenstertitel) und wird bei einer
  Exception zurückgerollt. Gleicher Titel ersetzt das alte Fenster. Modell: `crates/scripting/src/ui.rs` + `ui.py`,
  Darstellung: `crates/app/src/script_windows.rs`. `ge.setClipboard(text)` legt Text in die Zwischenablage.
- Zahlenfelder melden beim Ziehen jeden Zwischenwert (`UiEvent::Dragging`, Live-Vorschau); das ganze Ziehen ist ein
  Undo-Schritt, abgeschlossen durch `Changed` beim Loslassen bzw. `DragEnd`. `number(..., live=False)` meldet erst
  nach dem Ziehen. Layout-Norm der Fenster (Formular-Raster, feste Fußleiste): „Fenster-Stil“ in `CLAUDE.md`.
- Menü „Skripte“ wie im GE in zwei Bereichen: **Standardskripte** (mitgeliefert, `crates/scripting/scripts/`, in die
  EXE eingebettet, `scripts/` neben der EXE hat Vorrang) und **Nutzerskripte** (`%APPDATA%/Better GE/scripts/`). Unterordner werden zu Untermenüs (Ordner zuerst,
  dann Skripte, alphabetisch); versteckte Ordner und `__pycache__` werden übersprungen.
- Alte GE-Lua-Skripte: kein Lua-Interpreter; einzelne werden in Python nachgebaut: „Export i3d Mapping“, „Place Objects
  on Terrain“, „Check Clip Distances“ (GE `checkClipDistances.lua`, mit Fenster statt Konfigurationsvariablen) und aus
  den Skripten des Nutzers „Random Rotation“, „Make Visible (incl. Children)“ (`Visibility.lua`), „Set Clip Distance“
  (`Clip.lua`) und „Array Tool“ (`Array.lua`, erweitert nach Blenders Array-Modifier).
- **Schutz** (`crates/scripting/src/sandbox.rs`): Skripte und Konsole schreiben nur in den Mod der offenen I3D, die Ordner
  von Better GE, Temp und freigegebene Ordner; keine Prozesse, kein Netzwerk, keine Registry, kein `ctypes`. Umgesetzt mit
  Audit-Hooks von Python. Funktionen der API, die selbst Dateien lesen oder schreiben, rufen vorher `check_read` bzw.
  `check_write` auf, **auch jede neue**. Abschaltbar unter Einstellungen → Skripte & MCP. Kein vollständiger Schutz gegen
  gezielte Ausbrüche, dafür bräuchte es einen eigenen Prozess.
- **MCP** (`crates/app/src/mcp.rs`): `betterGE --mcp` ist der stdio-Server für KI-Programme und reicht Aufrufe über
  127.0.0.1 mit Schlüssel an den laufenden Editor weiter. Werkzeuge: `run_python`, `api_reference`, `status`, [`spatial` und `screenshot`](mcp-scene.md),
  `undo` (nur eigene Schritte), `read_log`. Engere Rechte als Skripte (auch Lesen nur in Mod, Basegame und freigegebenen
  Ordnern), Zeitlimit, ein Undo-Schritt „MCP“ je Aufruf. Speichern bleibt beim Nutzer. Standard: aus.
- Optional später: WASM-Plugins für sehr rechenintensive Erweiterungen.

## Entscheidungen 2026-12-08
- Mehrere Viewports: später, Architektur lässt es zu; MVP hat einen Viewport.

## Workspace-Layout
```
crates/shapes    – i3d.shapes: Cipher, Container, Entities (Mesh, Spline, NavMesh, Tree roh)
crates/i3dxml    – i3d-XML verlustfrei + kanonischer GE-Writer
crates/terrain   – GDM, GRLE
crates/scene     – Dokumentmodell, Befehle, Undo/Redo; Asset-Katalog (`asset_catalog`) und Übernehmen von Dateien (`asset_files`)
crates/assets    – Texturen: Pfadauflösung (.png→.dds), DDS (BC1–BC7, DX10, Masken), PNG, Mips, CPU-BC-Dekompression;
                   Shader-XMLs (`shader_xml`: Parser, Material-Auflösung, Shader-Familien, docs/format/shaders.md)
crates/render    – wgpu-Renderer (Materialien: Textur-Binding-Array „bindless“, GGX, Passes deckend/Alpha-Test/Blending,
                   Shader-Familien: Baum-Laub mit Maske, Halbkugel-Oktaeder-Impostor)
crates/model_import – glTF/GLB, FBX, OBJ → Shapes, Materialien, DDS
crates/bridge    – Blender-Brücke (Export, Abgleich, Add-on in blender_addon/)
crates/app       – Binary `betterGE` (egui + egui_dock); ReferenceNodes: `references.rs` (Hintergrund-Loader,
                   Bibliothek, Flattening), Geometrie per `SceneRenderer::append_geometry` an die Arena gehängt
```
Tests: `cargo test` (schnell, nutzt mapUS/samples falls vorhanden), `cargo test -- --ignored` (Basegame-Sweep).
Bugs aus Nutzer-Meldungen bekommen zuerst einen roten Regressionstest, dann den Fix.
