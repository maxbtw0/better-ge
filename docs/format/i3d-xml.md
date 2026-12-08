# .i3d (XML) – Beobachtungen

- Kodierung iso-8859-1, `<i3D version="1.6">`, GE 10.0.14.
- **GE-Speicherformat ist stabil:** Laden + Speichern ändert nur (a) die Kamera `persp` und (b) sortiert `<File>`-Einträge
  nach `filename` (Bytevergleich, `$data/…` vor `data/…`). Sonst bleibt jede Zeile identisch [GE, T2/T3/T4].
  ⇒ Ein eigener Writer kann GE-identisch schreiben; Ziel: verlustfreier Roundtrip.
- Beim Speichern schreibt GE die referenzierten Terrain-Dateien an ihre Pfade zurück – auch `$data/…` ins Basegame (T2)!
- .shapes beim Speichern: neuer Seed, andere Entity-Reihenfolge, Collision-Attachments neu gekocht (≈ 616 mit abweichenden
  Füllbytes – nicht deterministisch), Meshdaten identisch.
- Tag-Inventar mapUS: Shape 87.328, TransformGroup 57.826, ReferenceNode 16.465, Light 2.026, Material 662, … (siehe Analyse).
