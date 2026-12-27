# Better GE 1.0.0 – Nutzertest unter Windows

Geprüft am 26.12.2026 mit der installierten EXE aus `Program Files\Better GE`. SHA-256 wie in `dist` zum Testzeitpunkt, `22E5FC0ABEA5A8576DC8ABA7E1A6668A5821492072FA5985FD6FFADA7D49FC45`. Englische Oberfläche, vorhandenes Benutzerlayout, Material und Materialliste aktiv. Die Beobachtungen beschreiben dieses Layout. Eine frische Installation mit Werkseinstellungen wurde nicht simuliert.

## Nachprüfung mit Better GE 0.9 Beta am 27.12.2026

Die folgenden Ergebnisse beziehen sich auf die Release-EXE in `dist`. Der ursprüngliche Testbericht folgt darunter.

- **Scenegraph** – Der Klick auf den zweiten Treffer von `T10_open` wählt `T10_open5` und schließt die Suche. Vorher teilten sich Treffer und Baumzeile die Kennung. Beide Fälle mit sichtbarer und eingeklappter Baumzeile sind als UI-Tests abgedeckt.
- **Rückgängig** – Nach Erstellen einer Spline, Strg+Z und Strg+N entsteht keine falsche Rückfrage mehr. Ein direkter Schreibzugriff auf die Shapes außerhalb der Historie bleibt als Änderung markiert.
- **Ladefehler** – Der Dialog nennt den Dateinamen und die Ursache. Bei fehlender Shapes-Datei erscheint der erwartete Pfad. Technische Details sind aufklappbar. `python scripts/test_load_errors.py` prüft die EXE mit defektem XML und fehlenden Shapes. Beide Benchmarks müssen mit Code 3 ohne FPS enden.
- **Speichern** – `cargo test --release -p scene --test stability -- --ignored` speichert eine zusätzliche Spline in einer separaten mapUS-Kopie, öffnet sie erneut, ändert einen Punkt in drei Durchläufen mit Undo und Redo und prüft beim Wiederöffnen Objektzahl und Geometrie. Der Test umfasst I3D und Shapes. Terrain-Raster, GIANTS Editor und Spiel sind davon ausgenommen.
- **Kombinierter Benchmark** – Bei 40 bewegten und 40 bearbeiteten Objekten kam es mit und ohne vorherige Reloads zu einem ungültigen XML-Zugriff. Verschieben erfolgt jetzt zwischen den Bearbeitungsfolgen. Damit trennt keine neue Transformation mehr das Rückgängigmachen vom Wiederholen der Duplikation.

### Belastungstest der korrigierten EXE

`dist/betterGE.exe --background --reloads 8 --bench 45 --bench-move 40 --bench-edit 40 tests/V1_Audit/mapUS.i3d`

Exitcode 0, ohne Befehlsfehler. 3.742 Frames bei durchschnittlich 83,1 FPS, P99 der Framezeit 70,86 ms. Die 40 ausgewählten Objekte ergeben 14 direkte Bewegungsziele, weil untergeordnete Knoten mit ihren Eltern verschoben werden. Gleichzeitig wurde das Testprogramm kompiliert. Die Messung dient der Stabilitätsprüfung.

| Speicher in MiB | Start | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Privat | 5482 | 6370 | 6350 | 6772 | 6421 | 6617 | 6440 | 6584 | 6547 |
| GPU belegt | 2823 | 2948 | 2948 | 2948 | 2948 | 2948 | 2948 | 2948 | 2947 |

Nach dem ersten Reload kein fortlaufender Anstieg. Der Lauf schließt ein langsames Speicherleck über mehrere Stunden nicht aus. Der separate Screenshot-Test des Fehlerdialogs überschritt unter paralleler Last zweimal sein Zeitlimit und lief allein in knapp zwei Sekunden durch.

## Ursprünglicher Testbericht vom 26.12.2026

## Prioritäten

### 1. Treffer im Scenegraph zuverlässig auswählbar machen

In einer Kopie von T10_splines nach `T10_open` suchen. Zwei Treffer stehen über dem vollständigen Baum. Im eingebauten UI-Test blieb nach Klick auf den ersten und in einem separaten Lauf auf den zweiten Treffer die Auswahl leer. Die Suche blieb stehen. Enter wählte den ersten Treffer und schloss die Suche. Der Klick auf den zweiten Eintrag im normalen Baum wählte ihn korrekt aus. Der Reiter Attributes zeigte dann T10_open5 mit ID 12.

Vor einem Fix mit echter Maus gegenprüfen. Die Koordinaten unten sind logische Punkte des Testlaufs mit 2000 × 1188 Bildpixeln und Faktor 1,25. Sie gelten nur für das getestete Layout. Die beiden Ergebnisse waren gleichzeitig auch als Zeilen im Baum sichtbar. Als Gegenprobe ein Objekt außerhalb des sichtbaren Baumabschnitts suchen.

```text
wait 40
click 72 112
type T10_open
wait 40
click 91 184
wait 45
shot Treffer.png
quit
```

Erwartung für den zweiten Treffer ist eine eindeutige Auswahl von T10_open5, die auch im Baum sichtbar wird. Die Bereiche „Treffer“ und „Gesamte Szene“ deutlicher trennen.

### 2. Speicherwarnung nach Undo klären

Im normalen Fenster mit Untitled starten, Create → Spline, Strg+Z, Alt+F4. Der Scenegraph zeigt wieder nur die Kamera. Die Statuszeile bestätigt Undo. Das Sternchen bleibt und der Dialog fragt nach Änderungen an „Map“. Ein identischer interner Dokumentstand wurde nicht nachgewiesen. Prüfen, ob nach Undo noch speicherrelevante Shapes existieren. Bei gleichem Stand die Warnung unterdrücken. Im Dialog denselben Namen wie im Fenstertitel verwenden und Speichern als Hauptaktion hervorheben.

### 3. Auswahl und Bearbeitung miteinander verbinden

- Create → Spline ist leicht zu finden. Auswahl im Baum und Statusmeldung funktionieren gut. Bei der Startkamera liegen Zahlen, Start-/Endmarken und Gizmo dicht übereinander. Bei Platzmangel nur das aktive Segment beschriften und „F zum Fokussieren“ anbieten.
- Material bleibt nach dem Anlegen aktiv und zeigt nur den Hinweis auf fehlendes Material sowie einen Link zur Materialliste. Hier direkt „Attribute öffnen“ anbieten. Das erhält die freie Tab-Wahl.
- In Attributes sind die drei Achsen nur über Farbe und Reihenfolge erkennbar. X, Y, Z sowie Einheiten ergänzen. Das erleichtert insbesondere die Unterscheidung von Position und Rotation.
- Ohne Terrain stehen nutzlose Pinseloptionen neben einer roten Warnung. Einen neutralen Hinweis mit passender Aktion zeigen und die Einstellungen deaktivieren. Bei geladener Karte klarer zwischen dem gewählten Foliage-Reiter und dem tatsächlichen Zustand „Brush off (select)“ unterscheiden.
- Die Materialliste ist auf der Karte hilfreich. Die Filter zeigen ihre Trefferzahlen direkt bei 663 Materialien. Im leeren Dokument hingegen belegt die leere Liste etwa ein Drittel der Höhe. Eine kompakte Startansicht als Option anbieten.
- Help → Controls und die Häkchen unter Window erleichtern die Orientierung. Bei Scripts trennt die erste Ebene nach Herkunft. Eine Suche nach Tätigkeit über eingebaute und eigene Skripte würde Einsteigern helfen.

### 4. Fehler verständlich und messbar machen

Bei abgeschnittener I3D und fehlender Shapes-Datei erschien ein Fehlerdialog. „errors“ und der technische Pfad erklären den nächsten Schritt kaum. Besser „Szene konnte nicht geöffnet werden“ mit Dateiname, konkreter Ursache und aufklappbaren Details. Bei fehlender Shapes-Datei den erwarteten Ablageort nennen.

Beide Fälle lieferten mit `--background --bench` Exitcode 0 und FPS für eine Ersatzszene. Automatisierte Tests können so fälschlich Erfolg melden. Bei Ladefehler den Benchmark abbrechen und einen Fehlercode liefern. Bis dahin zusätzlich die Ausgabe auf „Loading failed“ prüfen.

## Belastung und Grenzen

Alle Dateitests liefen auf Kopien unter `tests/V1_Audit`. Die installierte App führte ihre eigenen Benchmarks und UI-Tests im Hintergrund aus. Keine Referenzkarte gespeichert. Screenshots und Logs bleiben lokal.

| Test | Ergebnis |
| --- | --- |
| T10-Splines, T14a-Shaderkugeln, Vario 700 | Je fünf Sekunden mit Bearbeitungen und Bewegung, regulär beendet. |
| Zweimal neu laden | T10 erfolgreich. T14a beim ersten Versuch nach 22 Sekunden vom Test abgebrochen, Wiederholung mit 60 Sekunden Limit erfolgreich. |
| T13-Kopie von mapUS | Ein Reload, dann zwölf Sekunden, 1.002 Frames, 719.535 Instanzen, 40 tatsächlich bewegte Objekte. Duplizieren, Löschen, Ausblenden, Umhängen und Undo liefen durch. Ø 83,5 FPS, Framezeit P99 29,22 ms. Einzelmessung, weitere Tests liefen zeitweise parallel. |
| Speicher der Karte | Vor und nach Reload privat 5.953 und 6.926 MiB, GPU belegt 2.878 und 3.002 MiB. Ein Reload reicht für keine Aussage über ein Speicherleck. |
| Vorschau | Log meldete Ersatzdarstellung für Varianten von buildingShader und clothesWindShader. Sichtbare Abweichungen zum Spiel wurden nicht geprüft. |

Kein reproduzierbarer Prozessabsturz in dieser Stichprobe. Kein Langzeittest, kein Speichern und Wiederöffnen bearbeiteter Karten, kein Blender-Transfer und kein Test im Spiel.
