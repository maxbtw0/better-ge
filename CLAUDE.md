# Better GE

Eigener Editor für GIANTS-Engine-Maps (Farming Simulator 25), funktional angelehnt an den GIANTS Editor,
aber nach den Bedürfnissen des Nutzers. Kommunikation mit dem Nutzer: Deutsch.

## Stand
Phase 0 (Formate) abgeschlossen, **Phase 1/2 (Rust-Backend + Editor-App)** in Arbeit (siehe `ROADMAP.md`). Erkenntnisse zum Binärformat stehen in
`docs/format/`. Jede Behauptung dort ist als **verifiziert** (Roundtrip/GE-Test) oder **Hypothese** markiert.

Architektur/Tech-Stack: `docs/architecture.md` (Rust, wgpu, egui-Docking, Python-API).

## Struktur
- `crates/` – Rust-Workspace: `shapes`, `i3dxml`, `terrain` (Formate), `collision` (tm/cm-Cooking, Bullet-Port),
  `scene` (Dokumentmodell, Undo, Cooking beim Speichern), `assets`
  (Texturen), `render` (wgpu), `scripting` (Python-Skripte, PyO3), `bridge` (Blender-Brücke + Add-on unter
  `crates/bridge/blender_addon/`), `app` (Binary `betterGE`, egui + egui_dock).
  Bauen/Starten: `cargo run --release -p app -- mapUS.i3d` · Tests: `cargo test --workspace` (Basegame-Sweeps: `-- --ignored`).
  Testmaps erzeugen: `cargo run -p scene --example make_t5` usw.
- `mapUS.i3d`, `mapUS.i3d.shapes`, `*.cache` – Referenzmap (Basegame-Kopie, FS25, GE 10.0.14). **Nie verändern.**
  `$data/...`-Pfade zeigen ins Basegame-Installationsverzeichnis.
- `packaging/` – `py -3.12 packaging/build.py` baut nach `dist/`: `betterGE.exe`, `betterGE-Setup.exe` (NSIS, pro Benutzer,
  mit eingebettetem Python und DXC), `better_ge_bridge.zip` (in Blender installierbar) und `blender_addon/`. Nur Add-on: `--addon`.
- `research/i3dshapes/` – Python-Referenzimplementierung (numpy) für .i3d.shapes:
  `cipher.py` (Stream-Cipher), `container.py` (Header/Entities, load/save), `parse.py` / `write.py` (Entity-Payloads),
  `roundtrip.py`, `scan.py`, `rebuild_test.py` (Verifikation).
- `research/terrain/` – GRLE- und GDM-Codec (byte-identisch zum Basegame).
- `research/i3dxml/` – verlustfreier i3d-XML-Reader/Writer + kanonische GE-Formatregeln.
- `research/*.py` – Analyse-/Verifikationsskripte (scan_all = Shapes-Sweep übers Basegame, terrain_roundtrip, gdm_roundtrip).
- `samples/` – aus dem Basegame kopierte Referenzdateien (gitignored).
- `tests/<Tn_name>/` – generierte Testmaps, die der Nutzer im GIANTS Editor öffnet. Protokoll: `docs/ge-tests.md`.

## Arbeitsweise
- Editor-Skripte (Menü „Skripte“) werden in **Python** geschrieben, nicht in Rust: eingebaute unter
  `crates/scripting/scripts/`. Die API liegt in `crates/scripting/src/api.rs`. Skripte verwenden
  `import betterGE as ge` und Aufrufe wie `ge.getSelected()`.
- Nach jeder Änderung am Editor eine Release-EXE mit `cargo build --release -p app` bauen,
  als `dist/betterGE.exe` bereitstellen und im Abschluss verlinken.
- Jede abgeschlossene Änderung direkt **committen** (ohne Rückfrage; Nachbesserungen folgen als weitere Commits).
  Fremde, nicht committete Änderungen im Arbeitsbaum als eigenen Commit davon trennen.
- Vom Nutzer gemeldete Bugs: zuerst roter Regressionstest, dann Fix.
- Jede Formathypothese wird zuerst per **Byte-Roundtrip** geprüft (parse → write → identisch zum Original),
  danach – wenn es um Semantik geht – per Testmap im GIANTS Editor durch den Nutzer.
- Testmaps immer in eigenen Ordnern unter `tests/`, Originale nie überschreiben.
- **Basegame** (`C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25`) nur lesen/kopieren, nie verändern.
  Achtung: GE-Speichern einer i3d mit `$data`-Pfaden schreibt ins Basegame! Vor Speichertests Pfade lokal umbiegen.
- Ausführen: `cd research && python -m i3dshapes.roundtrip ../mapUS.i3d.shapes`
- Externe Community-Quellen (nur Referenz, nicht ins Repo kopieren außer Key-Tabelle): siehe `docs/format/sources.md`.
