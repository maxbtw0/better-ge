# Better GE

Vollwertiger Ersatz für den GIANTS Editor (GE) im Farming Simulator 25: bearbeitet I3Ds aller Art, also Maps, Fahrzeuge,
Gebäude, Geräte und andere Objekte samt den Mods dazu. Funktional angelehnt an den GE, aber nach den Bedürfnissen des Nutzers.
Kein reiner Map-Editor: In Texten und Doku „I3D“ schreiben, „Map“ nur bei Dingen, die es nur auf Maps gibt (Terrain, Felder, Straßen).
Kommunikation mit dem Nutzer: Deutsch.

## Stand
Phase 0 (Formate) abgeschlossen, Backend, Editor-App und Werkzeuge laufen und werden ausgebaut. Öffentliche Roadmap: `ROADMAP.md`.
Interne Planung nur lokal unter `docs/intern/` (nie committen): `aufgaben.md` (offene Punkte), `ROADMAP.md`, `ROADMAP-CONVERTER.md`.
Erkenntnisse zum Binärformat stehen in
`docs/format/`. Jede Behauptung dort ist als **verifiziert** (Roundtrip/GE-Test) oder **Hypothese** markiert.

Architektur/Tech-Stack: `docs/architecture.md` (Rust, wgpu, egui-Docking, Python-API).

## Struktur
- `crates/` – Rust-Workspace: `shapes`, `i3dxml`, `terrain`, `anim` (Formate), `collision` (tm/cm-Cooking, Bullet-Port), `navmesh` (Recast wie im GE),
  `scene` (Dokumentmodell, Undo, Cooking beim Speichern), `assets`
  (Texturen), `render` (wgpu), `scripting` (Python-Skripte, PyO3), `model_import` (glTF/GLB, FBX, OBJ), `i18n` (Sprache, `locales/de.json`) mit `i18n_macros`, `bridge` (Blender-Brücke + Add-on unter
  `crates/bridge/blender_addon/`), `app` (Binary `betterGE`, egui + egui_dock), `setup` (Installer/Deinstaller).
  Bauen/Starten: `cargo run --release -p app -- mapUS.i3d` · Tests: `cargo test --workspace` (Basegame-Sweeps: `-- --ignored`).
  Testmaps erzeugen: `cargo run -p scene --example make_t5` usw.
  Shapes-Dateien eines Ordners gegen eine feste i3d durchprobieren (nur Debug, nicht im Installer):
  `cargo run --release -p scene --example probe_shapes -- map.i3d ordner`.
- `mapUS.i3d`, `mapUS.i3d.shapes`, `*.cache` – Referenzmap (Basegame-Kopie, FS25, GE 10.0.14). **Nie verändern.**
  `$data/...`-Pfade zeigen ins Basegame-Installationsverzeichnis.
- `packaging/` – `py -3.12 packaging/build.py` baut nach `dist/`: `betterGE.exe`, `betterGE-Setup.exe` (`crates/setup` mit
  angehängten Programmdateien, Python und DXC; Test ohne Spuren: `--silent --sandbox ordner`, Bilder: `--shots ordner`), `better_ge_bridge.zip` (in Blender installierbar) und `blender_addon/`. Nur Add-on: `--addon`.
- `research/i3dshapes/` – Python-Referenzimplementierung (numpy) für .i3d.shapes:
  `cipher.py` (Stream-Cipher), `container.py` (Header/Entities, load/save), `parse.py` / `write.py` (Entity-Payloads),
  `roundtrip.py`, `scan.py`, `rebuild_test.py` (Verifikation).
- `research/terrain/` – GRLE- und GDM-Codec (byte-identisch zum Basegame).
- `research/anim/` – Leser/Schreiber für `.i3d.anim`, Prüfung mit `research/anim_check.py`.
- `research/i3dxml/` – verlustfreier i3d-XML-Reader/Writer + kanonische GE-Formatregeln.
- `research/*.py` – Analyse-/Verifikationsskripte (scan_all = Shapes-Sweep übers Basegame, terrain_roundtrip, gdm_roundtrip).
- `crates/app/src/headless/` – Betrieb ohne Fenster: CLI, Sitzungen und eigenständiger MCP-Server (`docs/headless.md`).
- `samples/` – aus dem Basegame kopierte Referenzdateien (gitignored).
- `tests/<Tn_name>/` – generierte Testszenen (Maps, Fahrzeuge, Gebäude, Materialien), die der Nutzer im GIANTS Editor öffnet. Protokoll: `docs/ge-tests.md`.

## Arbeitsweise
- Editor-Skripte (Menü „Skripte“) werden in **Python** geschrieben, nicht in Rust: eingebaute unter
  `crates/scripting/scripts/`. Die API liegt in `crates/scripting/src/api.rs`. Skripte verwenden
  `import betterGE as ge` und Aufrufe wie `ge.getSelected()`. API-Funktionen, die Dateien lesen oder schreiben, fragen vorher
  `sandbox::check_read` bzw. `check_write`. MCP-Server: `crates/app/src/mcp.rs`, Test im Hintergrund mit `--mcp-dir ordner`.
- Nach jeder Änderung am Editor eine Release-EXE mit `cargo build --release -p app` bauen,
  als `dist/betterGE.exe` bereitstellen und im Abschluss verlinken.
- Better GE automatisch nur mit `--background` starten (zusammen mit `--ui-script datei` oder `--bench s`), damit der
  Nutzer weiterarbeiten kann: kein Fokus, keine Fenster auf dem Bildschirm, keine Dialoge, Einstellungen bleiben unberührt
  (`crates/app/src/background.rs`). Direkt aus der Shell starten, nicht mit `Start-Process` (öffnet ein Konsolenfenster).
  Dateidialoge immer über `crate::file_dialog::FileDialog`, fremde Programme erst nach `crate::background::blocked(…)`.
- Jede abgeschlossene Änderung direkt **committen** (ohne Rückfrage; Nachbesserungen folgen als weitere Commits).
  Fremde, nicht committete Änderungen im Arbeitsbaum als eigenen Commit davon trennen.
- Vom Nutzer gemeldete Bugs: zuerst roter Regressionstest, dann Fix.
- Jede Formathypothese wird zuerst per **Byte-Roundtrip** geprüft (parse → write → identisch zum Original),
  danach – wenn es um Semantik geht – per Testszene im GIANTS Editor durch den Nutzer.
- Testszenen immer in eigenen Ordnern unter `tests/`, Originale nie überschreiben.
- **Basegame** (`C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25`) nur lesen/kopieren, nie verändern.
  Achtung: GE-Speichern einer i3d mit `$data`-Pfaden schreibt ins Basegame! Vor Speichertests Pfade lokal umbiegen.
- Ausführen: `cd research && python -m i3dshapes.roundtrip ../mapUS.i3d.shapes`
- Externe Community-Quellen (nur Referenz, nicht ins Repo kopieren außer Key-Tabelle): siehe `docs/format/sources.md`.

## Sprache
- Die Oberfläche gibt es auf Englisch und Deutsch (Einstellungen → Darstellung). Im Quelltext steht jeder angezeigte Text
  **auf Englisch** in `t!("…")` (Syntax wie `format!`), in Konstanten in `i18n::tn!("…")` und wird beim Anzeigen mit
  `i18n::tr` übersetzt. Die deutsche Fassung kommt nach `crates/i18n/locales/de.json`. `cargo test -p i18n` meldet fehlende
  und verwaiste Übersetzungen.
- Gleicher englischer Text mit verschiedener Bedeutung: Zusatz `t!("Back##side")`, wird nicht angezeigt.
- Gespeicherte Werte (Config, I3D, Caches) und Vergleiche nie aus übersetztem Text bilden.
- **Python-Skripte** sind samt Name, Texten und Kommentaren nur Englisch, ebenso die Fehlermeldungen der Skript-API.
- Das **Log** ist immer englisch: Meldungen aus `t!` übersetzt `i18n::english` in `logging.rs` zurück.

## Fenster-Stil (Skriptfenster und Editor-Dialoge)
Ziel: ruhige, einheitliche Fenster wie in Blender. Nichts „hingeklatscht“, jede Breite folgt einer Norm.
- **Aufbau von oben nach unten:** optional eine Quellen-/Kopfzeile, dann thematische **Gruppen** (`win.group("Titel")`),
  dann eine **Statuszeile** (`label`), unten die **Fußleiste** (`win.footer()`). Keine losen Widgets zwischen Gruppen.
- **Fußleiste:** fest und deckend, Inhalt scrollt darüber. Links nur Optionen, die die Fußleisten-Aktionen betreffen
  (z. B. „Live-Vorschau“). Rechts die Buttons in der Reihenfolge Schließen/Abbrechen → Nebenaktion → **Hauptaktion**
  (`primary=True`, genau eine, ganz rechts). Buttons haben eine einheitliche Mindestbreite.
- **Formular-Raster:** Zahl-, Auswahl- und Textfelder mit Beschriftung stehen in einer gemeinsamen, linksbündigen
  Beschriftungsspalte für das ganze Fenster. Die Eingaben füllen die restliche Breite, damit alle Eingaben fluchten.
  Checkboxen stehen linksbündig ohne Beschriftungsspalte.
- **Gruppen** nehmen immer die volle Breite ein. **Zeilen** (`row()`) teilen ihre Breite gleichmäßig auf, z. B. X/Y/Z
  mit kurzen Beschriftungen. Feste Breiten (`width=`) nur, wenn ein Element bewusst schmaler sein soll.
- **Abhängige Felder** werden ausgegraut (`setEnabled(False)`), nicht ausgeblendet. Beispiel: „Länge“ nur bei
  „Länge einpassen“.
- **Live-Vorschau:** Werkzeuge mit sichtbarem Ergebnis aktualisieren sofort, auch beim Ziehen an Zahlenfeldern
  (Standard `live=True`). Ein ganzes Ziehen ist ein Undo-Schritt. Bei reinen Lageänderungen verschieben statt neu
  anlegen. „Anwenden“ behält das Ergebnis und lässt das Fenster für den nächsten Durchgang offen. „Schließen“/X
  verwirft eine nicht angewendete Vorschau.
- **Texte:** Englisch im Quelltext, Deutsch in `de.json` (siehe „Sprache“), Einheiten in Klammern („Length (m)“, „X °“). Tooltips erklären das Warum, nicht das Offensichtliche.
  Meldungen ins Log mit Anzahl („3 object(s) …“).
- **Fenstergröße** (`width`/`height`) so wählen, dass alles ohne Scrollen sichtbar ist. Richtwert: Breite 420–480.
- **Rahmen:** nie `egui::Window` oder `egui::Modal` direkt, sondern `crates/app/src/dialog.rs`: `dialog` (Werkzeuge),
  `prompt` (Fragen, Meldungen, einzelne Eingabe; Enter = Hauptaktion, Escape = Abbrechen), `info_window` (Hilfe).
  Keine Meldungsfenster von Windows. Akzent-Buttons nur über `theme.primary_button`, Akzent als Text über `accent_text`.
- Umsetzung des Rasters: `crates/app/src/script_windows.rs`. Neue Widgets müssen diese Regeln einhalten.
