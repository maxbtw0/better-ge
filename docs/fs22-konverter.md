# FS22-Mods für FS25 konvertieren

Der Katalog startet erst nach der Bestätigung der Konvertierung. Wer direkt eine
I3D öffnet oder beim Öffnen eines Mods „Nein“ wählt, lädt weder den Katalog noch
die Vergleichsregeln.

## Bedienung

Die Startseite zeigt den Inhalt des Mods, eigene Lua-Skripte und die Art der
Entscheidung. Katalog, Vergleich und Materialoption stehen unter **Erweitert**.

- **Automatisch entscheiden** nimmt bei fehlenden Dateien das FS22-Original,
  sonst den FS25-Ersatz. Mehrfach belegte I3D-IDs löst die Automatik nur auf,
  wenn genau ein Ziel existiert oder den gesuchten Namen trägt. Unklare Stellen
  bleiben offen. Das Protokoll nennt jede Entscheidung.
- **Selbst entscheiden** fragt einzeln nach. Die Empfehlung ist vorausgewählt,
  Enter übernimmt sie. **Rest automatisch** beendet die Fragen.
- **Abbrechen** schreibt keinen Mod.

Ohne Fenster, auch für KI-Programme: siehe [Headless-Modus](headless.md#fs22-mod-konvertieren).

### Abhängigkeiten

Braucht ein Mod andere Mods (`<dependencies>` in der modDesc oder Pfade mit `$moddir$`), nennt die Startseite sie als
Warnung. FS22-Mods laufen nicht im FS25, deren Teile fehlen also nach der Konvertierung. Der Konverter entfernt die
Einträge aus der modDesc, weil das Spiel den Mod sonst nicht lädt.

### Maps

Maps durchlaufen zusätzlich `scene::map_upgrade`: Höhenmodell in doppelter Auflösung, Bodentexturen, Pflanzen,
Feldboden, Felder, Kollisionen und Map-Konfiguration. Die Einzelheiten stehen in
[format/map-fs22.md](format/map-fs22.md).

Vor dem Schreiben zeigt der Konverter die **Zuordnung** zum Absegnen, auch bei „Automatisch entscheiden“. Je Zeile
stehen Name, Flächenanteil und Vorschlag. Gelb markiert ist, was kein eindeutiges Gegenstück hat. „Texturen aus“ wählt
die Basegame-Map, deren Texturen und Pflanzen bevorzugt werden.

- Jede Bodentextur bekommt einen Vorschlag aus dem FS25: erst nach dem Material im Namen, dann nach dem Aussehen der
  Diffuse. Das gilt auch für eigene Texturen der Map. „Original behalten“ wandelt sie in das Texturformat des FS25 um.
- Eigene Füllsorten der Map behalten ihre Bilder und bekommen Relief und Werte einer ähnlichen Sorte des FS25.
- Trigger-Symbole, Wasser und Materialien mit Fahrzeug-Shader werden auf den FS25 umgestellt.
- Eine Pflanze wird nur ersetzt, wenn alle auf der Map benutzten Wachstumszustände ein Gegenstück haben. Sonst bleibt
  das FS22-Original samt Fruchtdaten.
- Gebäude und Fahrzeuge aus fehlenden Mods, DLCs oder dem FS22 fallen aus den Startdateien der Map. Der Bericht nennt sie.
- Kann ein Gebäude nicht konvertiert werden, bleibt es wie im FS22 und steht als Fehler im Bericht. Die Map entsteht
  trotzdem.
- Wetter, Tiere, Klang, NPCs, Ballen und Effekte kommen aus der Basegame-Map.

Mod im Test konvertieren: `BETTER_GE_FS22_MAP=<entpackter Mod> BETTER_GE_OUT=<neuer Ordner> cargo test -p app
converts_one_mod -- --ignored`.

### Eigene Lua-Skripte

FS22-Skripte werden nicht konvertiert. Der Konverter nimmt sie standardmäßig aus
der modDesc: Skriptdateien, eigene Spezialisierungen und eigene Klassen. Die
Fahrzeug- und Gebäudetypen behalten ihre eingebauten Funktionen, der Mod soll so
im Spiel erscheinen. Es fehlen nur die Zusatzfunktionen. Die Dateien bleiben im
Mod. Mit dem Häkchen auf der Startseite lassen sich die Skripte aktiv lassen.

### Eigene Shop-Kategorien

FS25 liest eigene Kategorien aus `modDesc.storeCategories.storeCategory` (steht
in `modDesc.xsd`). Einträge des FS22-Skripts `AddStoreCategory.lua`
(`newStoreCategory`) werden dorthin übernommen, das Skript entfällt. Kategorien
mit Fahrzeugen zum Selberfahren kommen in den Bereich `DRIVABLES`, andere in
`MISC` oder `OBJECTS`. Namen, die mit einer Ziffer beginnen, erhalten den Vorsatz
`category_`, auch in den Fahrzeugen. Einen eigenen Shop-**Bereich** (`storeType`
wie im LSFM Farm Equipment Pack) kennt das Schema nicht, dafür braucht ein Mod
weiterhin ein Skript. Status im Spiel: **Hypothese**, Test steht aus.

## Vergleich und Regeln

1. In den Einstellungen die Spielordner von FS25 und FS22 prüfen.
2. Im Konvertierungsdialog unter **Erweitert** **Mit FS22 vergleichen** wählen. Dieser Schritt ist
   optional. Er liest beide Installationen und speichert die abgeleiteten Regeln
   im Benutzer-Cache. Der nächste Mod kann sie ohne erneuten Vergleich verwenden.
3. Die Zusammenfassung aufklappen. Die erste Zahl einer Zuordnung zählt die
   Belege für dieses Ziel, die zweite alle vergleichbaren Beobachtungen. Die
   Beispiele nennen die betreffenden XML-Dateien.
4. **Konvertieren** schreibt einen neuen Mod-Ordner. Die Prüfung läuft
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

## Entscheidungen für einen Mod

Bei fehlenden Schneidwerken fasst der Konverter die betroffenen Fahrzeug-XMLs
pro Quellpfad zusammen. Er prüft für bekannte Alternativen den Anschluss
`cutter` auf beiden Seiten, Shop-Kategorie, Preis, Sichtbarkeit und eine
Shop-Empfehlung eines FS25-Referenzfahrzeugs. Breite und Preis stehen im Dialog.
Vorhandene Empfehlungen werden nicht doppelt angeboten. Die Passform am
Fahrzeug und die tatsächliche Verfügbarkeit im Spiel bleiben zu testen.
**Shop-Empfehlung entfernen** löscht den Verweis in den genannten
Shop-Einträgen. Das Fahrzeug und seine Anbaupunkte bleiben erhalten.

Bei mehrfach belegten I3D-IDs zeigt der Dialog die Zielpfade, die Knotennamen
und direkte XML-Verwendungen. Nur aufgelöste Ziele sind auswählbar. Die Wahl
gilt für die angezeigte XML-Datei. Gleiche IDs mit identischem Ziel fasst der
Konverter automatisch zusammen. **Offenlassen** bewahrt die unterschiedlichen
Ziele bzw. den fehlenden Shop-Pfad. Diese Entscheidungen werden nicht für
andere Mods gespeichert. Testläufe ohne Dialog lassen sie offen.

Bei zwei `attachable`-Blöcken mit direkten Knotenpfaden prüft der Konverter
die Anhängepunkte und oberen Referenzknoten beider Blöcke. Sind die Pfade nur
in einem der Blöcke vollständig, kann der andere Block entfernt werden.
Dabei entfallen **alle** darin enthaltenen Angaben. Bei der Sipma Z274 betrifft
das auch die Stütze und die Bremskraft. Bei Unsicherheit **Offenlassen** wählen.

## Gebäude und Fahrzeuge

Fehlende Dekorationen unter `$data/maps/textures/shared/props/` kann der
Konverter aus der FS22-Installation übernehmen. Dazu prüft er die von den
Gebäuden verwendeten Knoten der jeweiligen I3D. Bei Übernahme liegen Szene
und Shapes unter `extraMaps/`, fehlende Texturen unter `extraTextures/`.
Die Auswahl **Nichts ändern** lässt den fehlenden Verweis stehen.

Die frühere Shop-Kategorie `animals` umfasst mehrere Funktionen. Für Mischwagen
verwendet der Konverter `forageMixers`, für Stroheinstreuer `strawBlowers`.
Bei anderen Fahrzeugen bleibt die Kategorie ohne passende Regel erhalten.
Feste Teilkollisionen der Mischwagen und ihre Trigger werden getrennt geprüft.

Fahrzeug-XMLs können eine Szene aus dem Spielordner verwenden, zum Beispiel
Schneidwerkswagen. Ihre Node-Pfade gehören zur FS22-Szene. Der Konverter
übernimmt diese daher nach `extraVehicles/`, auch wenn FS25 eine gleichnamige
Szene enthält. Fehlt die FS22-Installation, bleibt die XML unverändert und
steht als Prüfhinweis im Protokoll.

Gewächshäuser, Objektlager, Siloerweiterungen und Verkaufsstationen sind in beiden Spielen fast gleich aufgebaut.
Eigene Gebäudetypen übernimmt der Konverter, wenn sie nur eingebaute Spezialisierungen kombinieren.
Unbekannte Kollisionsmasken an Gebäuden leitet er aus den Objektbits ab. Das Protokoll nennt jede
Ableitung mit „Prüfen – Kollision“. Verschiedene Zäune an einem Stall werden vereinheitlicht, einzelne Tore entfallen.

Einige Texturen heißen in FS25 gleich, sind aber anders aufgeteilt, vor allem Feldpflanzen. FS22-Modelle zeigen damit
falsche Ausschnitte oder undurchsichtige Rechtecke. Der Konverter legt dann die FS22-Fassung unter `extraTextures/` ab.

Fehlt ein Reifen- oder Leuchtenmodell in FS25, liegt das FS22-Original samt Texturen unter `extraShared/` und
`extraTextures/`. Listen mit Auftragsfahrzeugen entfallen, weil FS25 andere Auftragstypen verwendet.

### In FS25 neue Funktionen

- Eigene Fahrzeugtypen erhalten die Spezialisierungen, die laut FS25-SDK immer
  zusammengehören: Reifenspuren, Lenkautomatik, KI-Modus und Baumautomatik.
- Pflüge erhalten eine Pflugfurche. Ihre Lage wird aus der Arbeitsfläche
  berechnet und lässt sich an den Knoten `plowShareStart`, `plowShareWidth` und
  `plowShareHeight` verschieben. Bei Geräten, die nur die Pflugfunktion nutzen
  (z. B. Tiefenlockerer), fragt der Konverter nach.
- Weidezäune an Ställen lassen sich beim Platzieren selbst setzen
  (`customizable`). FS25 erlaubt das für einen Abschnitt je Stall, kurze Stücke
  bleiben fest. Die Lauffläche der Tiere entsteht aus dem Zaun und dem
  Stallboden. Fehlt der Stallboden im Modell, bleibt der Zaun fest.
- Krane mit Baumautomatik schwenken in FS25 um die Y-Achse. Der Konverter
  stellt Krane um, die sich in FS22 um die Z-Achse drehen.
- Blitzleuchten verwenden den Doppelblitz mit Pause aus FS25 (`multiBlink`) und
  eine eigene Lichttextur neben dem Modell (`*_lights.dds`).
  Der schnelle Takt aus FS22 wirkte in FS25 wie Dauerlicht.
- Unterlenker passen sich nicht an die Gerätebreite an, solange links und rechts
  im Modell nicht getrennt sind. Das Protokoll nennt die Anzahl.

## Protokoll lesen

Die Meldungen im Konvertierungsteil beschreiben unter anderem fehlende
Originaldateien und den jeweiligen Ersatz. Der Abschnitt **FS25-Prüfung**
beschreibt die fertige Ausgabe. Er prüft unter anderem lokale und externe
Dateiverweise, Material- und Shader-IDs, Mappings, Vorlagen und Shop-Kategorien.
Ein unbekannter Katalogeintrag kann auch eine mod-eigene Definition sein.
Node-Pfade und Materialslots werden gegen die Hauptszene geprüft.
Shader-Hinweise gruppieren die betroffenen Materialien je Szene und nennen
direkt zugewiesene Shapes mit Node-ID und Slot (Zählung ab 0).

Bei der Materialkonvertierung trennt der Konverter für unterstützte
Fahrzeuglichter blinkende UV-Bereiche von dauerhaft leuchtenden. Einfache
Impulse verwenden `blinkSimple`, Mehrfachimpulse `blinkMulti`. Lauflichter
verwenden `blinkSimple` mit Lichttyp 3 und den zweiten UV-Satz.
Bei Glow-Materialien übernimmt er Frequenz und Phase. FS25 verwendet eine
andere Helligkeitskurve. Im Spiel daher auch Ein- und Ausschaltzeiten prüfen.

Die Prüfung führt kein Lua aus und simuliert weder Physik noch Rendering.
Varianten, Licht, Bewegung, Sounds und Funktionen im Spiel prüfen.

## Regressionstests

- `BETTERGE_SOURCES` nennt für den Sweep einzelne Archive (mit `;` getrennt), z. B. aus `samples/modhub`.
- `cargo test -p app fs22` führt die regulären Konvertertests aus.
- `cargo test -p app batch::catalog -- --include-ignored --nocapture` prüft
  zusätzlich die installierten Spiele.
- `cargo test -p app full_sample_sweep -- --ignored --nocapture` verarbeitet
  die Originalmods aus `samples` und `samples/to_convert` mit vier Mods
  gleichzeitig. Der Test bevorzugt
  verfügbare FS25-Alternativen und übernimmt ansonsten verfügbare Originale.
  `BETTERGE_SWEEP` bestimmt einen neuen Ausgabeordner. Wenn
  `BETTERGE_BASELINE` auf vorhandene Vergleichsausgaben zeigt, prüft derselbe
  Validator beide Stände und schreibt `Vergleich.txt` mit behobenen (−),
  neuen (+) und verbliebenen (=) Befunden pro Mod. Gibt es für einen Mod noch
  keine frühere Ausgabe, stehen seine Befunde separat im Bericht. Sie fließen
  erst beim nächsten Vergleich mit dieser Ausgabe in die Differenz ein.
