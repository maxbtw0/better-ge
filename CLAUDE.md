# bettereditor

Eigener Editor für GIANTS-Engine-Maps (Farming Simulator 25), funktional angelehnt an den GIANTS Editor,
aber nach den Bedürfnissen des Nutzers. Kommunikation mit dem Nutzer: Deutsch.

## Stand
Aktuell **Phase 0 – Formatklärung** (siehe `ROADMAP.md`). Erkenntnisse zum Binärformat stehen in
`docs/format/`. Jede Behauptung dort ist als **verifiziert** (Roundtrip/GE-Test) oder **Hypothese** markiert.

Architektur/Tech-Stack: `docs/architecture.md` (Rust, wgpu, egui-Docking, Python-API).

## Struktur
- `mapUS.i3d`, `mapUS.i3d.shapes`, `*.cache` – Referenzmap (Basegame-Kopie, FS25, GE 10.0.14). **Nie verändern.**
  `$data/...`-Pfade zeigen ins Basegame-Installationsverzeichnis.
- `research/i3dshapes/` – Python-Referenzimplementierung (numpy) für .i3d.shapes:
  `cipher.py` (Stream-Cipher), `container.py` (Header/Entities, load/save), `parse.py` / `write.py` (Entity-Payloads),
  `roundtrip.py`, `scan.py`, `rebuild_test.py` (Verifikation).
- `research/terrain/` – GRLE- und GDM-Codec (byte-identisch zum Basegame).
- `research/i3dxml/` – verlustfreier i3d-XML-Reader/Writer + kanonische GE-Formatregeln.
- `research/*.py` – Analyse-/Verifikationsskripte (scan_all = Shapes-Sweep übers Basegame, terrain_roundtrip, gdm_roundtrip).
- `samples/` – aus dem Basegame kopierte Referenzdateien (gitignored).
- `tests/<Tn_name>/` – generierte Testmaps, die der Nutzer im GIANTS Editor öffnet. Protokoll: `docs/ge-tests.md`.

## Arbeitsweise
- Jede Formathypothese wird zuerst per **Byte-Roundtrip** geprüft (parse → write → identisch zum Original),
  danach – wenn es um Semantik geht – per Testmap im GIANTS Editor durch den Nutzer.
- Testmaps immer in eigenen Ordnern unter `tests/`, Originale nie überschreiben.
- **Basegame** (`C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25`) nur lesen/kopieren, nie verändern.
  Achtung: GE-Speichern einer i3d mit `$data`-Pfaden schreibt ins Basegame! Vor Speichertests Pfade lokal umbiegen.
- Ausführen: `cd research && python -m i3dshapes.roundtrip ../mapUS.i3d.shapes`
- Externe Community-Quellen (nur Referenz, nicht ins Repo kopieren außer Key-Tabelle): siehe `docs/format/sources.md`.
