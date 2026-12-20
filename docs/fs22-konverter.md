# FS22-Mods für FS25 konvertieren

Der Katalog startet erst nach der Bestätigung der Konvertierung. Wer direkt eine
I3D öffnet oder beim Öffnen eines Mods „Nein“ wählt, lädt weder den Katalog noch
die Vergleichsregeln.

## Vergleich und Regeln

1. In den Einstellungen die Spielordner von FS25 und FS22 prüfen.
2. Im Konvertierungsdialog **Mit FS22 vergleichen** wählen. Dieser Schritt ist
   optional. Er liest beide Installationen und speichert die abgeleiteten Regeln
   im Benutzer-Cache. Der nächste Mod kann sie ohne erneuten Vergleich verwenden.
3. Die Zusammenfassung aufklappen. Die erste Zahl einer Zuordnung zählt die
   Belege für dieses Ziel, die zweite alle vergleichbaren Beobachtungen. Die
   Beispiele nennen die betreffenden XML-Dateien.
4. **Alle konvertieren** schreibt einen neuen Mod-Ordner. Die Prüfung läuft
   vor der Freigabe des fertigen Ordners. Das Protokoll liegt daneben.

Fest hinterlegte Zuordnungen haben Vorrang. Neue Regeln für Soundvorlagen,
Materialvorlagen und Shop-Kategorien brauchen mindestens fünf übereinstimmende
Belege im selben XML-Kontext und ein bekanntes FS25-Ziel. Bei unterschiedlichen
Zielen prüft der Vergleich auch den Fahrzeug- oder Gebäudetyp. Dateialternativen
bleiben Vorschläge. Eine gespeicherte Entscheidung gilt nur bei gleichem
Quellpfad und identischen verfügbaren Optionen.

Der Vergleich prüft bei verschobenen Modellen Marke, Namen, technische Merkmale,
Knoten und Materialien. Er akzeptiert nur beidseitig eindeutige Treffer.
Diese Treffer und die beobachteten I3D-Unterschiede sind Hinweise. Bei der
Umbenennung von Shaderparametern von `Position` auf `Pos` prüft er zusätzlich
die Deklarationen beider Spiele auf gleichen Typ, gleiche Gruppe und Arraygröße.

Bei geänderter Installation oder Spielversion verlieren die gespeicherten
Vergleichsregeln ihre Gültigkeit. Nach manuellen Änderungen tief im Spielordner
**Neu erfassen** und anschließend **Mit FS22 vergleichen** wählen. Persönliche
Dateientscheidungen lassen sich separat zurücksetzen.

## Protokoll lesen

Die Meldungen im Konvertierungsteil beschreiben unter anderem fehlende
Originaldateien und den jeweiligen Ersatz. Der Abschnitt **FS25-Prüfung**
beschreibt die fertige Ausgabe. Er prüft unter anderem lokale und externe
Dateiverweise, Material- und Shader-IDs, Mappings, Vorlagen und Shop-Kategorien.
Ein unbekannter Katalogeintrag kann auch eine mod-eigene Definition sein.
Node-Pfade und Materialslots werden gegen die Hauptszene geprüft.

Die Prüfung führt kein Lua aus und simuliert weder Physik noch Rendering.
Varianten, Licht, Bewegung, Sounds und Funktionen im Spiel prüfen.

## Regressionstests

- `cargo test -p app fs22` führt die regulären Konvertertests aus.
- `cargo test -p app batch::catalog -- --include-ignored --nocapture` prüft
  zusätzlich die installierten Spiele.
- `cargo test -p app full_sample_sweep -- --ignored --nocapture` verarbeitet
  die Originalmods aus `samples` und `samples/to_convert`. Der Test bevorzugt
  verfügbare FS25-Alternativen und übernimmt ansonsten verfügbare Originale.
  `BETTERGE_SWEEP` bestimmt einen neuen Ausgabeordner. Wenn
  `BETTERGE_BASELINE` auf vorhandene Vergleichsausgaben zeigt, prüft derselbe
  Validator beide Stände und schreibt `Vergleich.txt`.
