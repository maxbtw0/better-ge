# Better GE

**Ein unabhängiger Editor für Maps und Mods im Landwirtschafts-Simulator 25.** Bearbeite I3D-Szenen, schick einzelne Bauteile direkt nach Blender und hol die Änderungen in deine offene Map zurück. Better GE läuft unter Windows und ist in Rust mit wgpu und egui geschrieben.

[Blender-Bridge](#blender-bridge) · [Ladezeiten](#ladezeiten) · [Werkzeuge](#werkzeuge) · [Python-API](#python-api) · [Schnellstart](#schnellstart)

![Better GE mit der US-Map, eingeblendeten Feldgrenzen, Road Toolkit rechts und Asset Browser unten](docs/images/better-ge.png)

## Blender-Bridge

Du willst die Durchfahrt einer Halle verbreitern. Die Halle steht schon an der richtigen Stelle, die Materialien sind zugewiesen und der Rest der Map soll bleiben, wie er ist. **Schick nur die Halle nach Blender.**

1. **In Better GE** wählst du die Halle im Scenegraph aus und klickst auf **Datei → Auswahl in Blender öffnen**. Better GE startet Blender mit dem integrierten Add-on. Die untergeordneten Objekte kommen mit.
2. **In Blender** verschiebst du die Torpfosten, passt das Mesh an und korrigierst die UVs. In der Seitenleiste **Better GE** findest du auch die GIANTS-Attribute und Materialien.
3. **An Better GE senden** bringt die Änderungen zurück. Prüfe die Liste und klicke auf **Übernehmen**. Mit einem einzigen Undo machst du die gesamte Übernahme rückgängig.

Du kannst die Durchfahrt direkt in der Map beurteilen, in Blender weiterarbeiten und erneut senden. Für größere Umbauten öffnest du über **Datei → In Blender öffnen** die ganze Szene.

**Was bleibt beim Austausch erhalten?** Eine unveränderte Mesh-Kopie teilt sich weiterhin die Geometrie mit dem Original. Bearbeitest du die Kopie, bekommt sie eine eigene Shape-ID. Die Bridge übernimmt dabei unter anderem die Material-Slot-Namen der Vorlage.

Bei [Tests mit Blender 4.2 und 5.3](docs/format/blender-bridge.md) erzeugte das Zurücksenden ohne Bearbeitung bei über 700 I3D-Dateien aus dem Basisspiel und allen 894 Verkehrssplines der US-Map keine Änderungen.

## Ladezeiten

Wie lange dauert es, dieselbe große Map zu laden? Auf dem Testrechner meldete Better GE **11,55 Sekunden**, der GIANTS Editor 10.0.14 **23,76 Sekunden**.

![Interne Ladezeiten für T17b im Vergleich. Better GE 11,55 Sekunden, GIANTS Editor 23,76 Sekunden.](docs/images/ladezeiten.svg)

Das ist eine Momentaufnahme mit je einem Lauf. Die Editoren messen unterschiedliche Abschnitte des Ladevorgangs. Die Zeit vom Doppelklick bis zur ersten möglichen Bearbeitung wurde dabei nicht gemessen.

<details>
<summary>Testaufbau und Messpunkte</summary>

- **Testmap** · Beide Editoren öffneten dieselbe [T17b-Variante der US-Map](docs/ge-tests.md) mit neu erzeugten Kollisionsdaten aus `tests/T17b_collision_cooking/mapUS.i3d`.
- **Rechner** · Intel Core i5-12600KF, NVIDIA GeForce RTX 3070, 32 GB RAM, Windows.
- **GIANTS Editor 10.0.14** · Die Zeile der Hauptdatei in `editor_log.txt` meldete 23.760,57 ms.
- **Better GE** · Der Release-Build meldete mit `betterGE.exe --bench 2 tests/T17b_collision_cooking/mapUS.i3d` vom Ladebeginn bis zur Ressourcenbereitschaft inklusive Texturen 11.550 ms. Die zwei Sekunden für die anschließende FPS-Messung zählen nicht dazu.
- **Reihenfolge** · GIANTS Editor zuerst, danach Better GE. Die Caches wurden nicht geleert. Der zweite Lauf kann von bereits gelesenen Dateien profitieren.

</details>

## Werkzeuge

### FS22-Mods nach FS25 konvertieren

Der Konverter ordnet **`colorMat`-Farben aus FS22 automatisch passenden FS25-Material-Presets zu**. Bei Fahrzeugen berücksichtigt er dafür auch die UV-Belegung des alten Fahrzeugshaders. So musst du die Materialzuweisungen eines Fahrzeugs nicht alle einzeln neu anlegen.

Die Konvertierung schreibt in einen neuen Mod-Ordner. Manche Vorlagen sind Annäherungen. Prüfe die mit **„Prüfen“** markierten Stellen im Protokoll und vergleiche Lack und Farbvarianten im Spiel. [Anleitung zum Konverter](docs/fs22-konverter.md)

### Asset Browser

Öffne **Fenster → Asset Browser**, suche etwa nach „Zaun“ und ziehe das passende Modell aus der Vorschau in die Szene. Der Browser durchsucht das Basisspiel, den aktuellen Mod und deinen eigenen Asset-Ordner. Mit **Auswahl speichern** kannst du eine ganze Objektgruppe wie eine dekorierte Hofeinfahrt später wiederverwenden.

Eingefügte Gebäude sind zunächst Modelle. Für die Funktion als Placeable im Spiel brauchst du zusätzlich den Eintrag in der `placeables.xml`.

### Road Toolkit

Zeichne unter **Fenster → Map → Road Toolkit** eine Spline, wähle Fahrbahnbreite, Belag und Markierungen und prüfe den Verlauf in der Live-Vorschau. Beim Generieren kannst du das Gelände an die Straße anpassen.

Für ein ganzes Straßennetz stehen T- und X-Kreuzungen, Abbiegestreifen, Kreisverkehre, Gehwege, Leitplanken und Leitpfosten zur Verfügung. Die Tests für Verkehr und Reifenspuren im Spiel stehen noch aus.

## Python-API

Die eingebauten Werkzeuge im Menü **Skripte** verwenden dieselbe öffentliche Python-API wie deine eigenen Skripte. Du kannst direkt mit dem [Quellcode der Standardskripte](crates/scripting/scripts) anfangen, eigene Fenster mit Live-Vorschau bauen oder wiederkehrende Arbeit automatisieren.

Speichere zum Beispiel diese Datei als `scripts/positionen.py` neben der EXE. Wähle Objekte aus und starte **Skripte → Nutzerskripte → positionen**. Die Konsole zeigt die Weltposition jedes ausgewählten Objekts an.

```python
import betterGE as ge

for objekt in ge.getSelected():
    x, y, z = ge.getWorldTranslation(objekt)
    print(f"{ge.getName(objekt)}  X {x:.2f}  Y {y:.2f}  Z {z:.2f}")
```

Ein Skriptlauf bündelt Änderungen an der Szene in einem Undo-Schritt. Bei einer Python-Ausnahme rollt Better GE diese Änderungen zurück.

[API im Quellcode](crates/scripting/src/api.rs) · [Objekte entlang einer Spline platzieren](crates/scripting/scripts/Splines/place_objects_along_spline.py) · [Felder aus XML erzeugen](crates/scripting/scripts/create_fields_from_xml.py)

## Schnellstart

**Better GE ist in Entwicklung.** Arbeite mit einer Kopie deines Mods und prüfe das Ergebnis vor der Veröffentlichung im GIANTS Editor und im Spiel.

1. Installiere unter Windows die Rust-Toolchain mit Cargo, die C++-Buildtools für MSVC und Python 3.12. Beim Start aus dem Quellcode muss Windows die `python3.dll` im Suchpfad finden. Der Installer bringt Python mit.
2. Starte im Projektordner den Editor mit deiner eigenen I3D-Datei.

   ```powershell
   cargo run --release -p app -- "C:\Mods\MeinHof\map.i3d"
   ```

3. Prüfe in den Einstellungen den FS25-Spielordner für `$data`-Pfade. Für die Bridge brauchst du eine lokale Blender-Installation. Falls Better GE sie nicht findet, hinterlege den Pfad unter **Einstellungen → Blender**.

Spielinhalte und Testmaps sind im Repository nicht enthalten. Mit `py -3.12 packaging/build.py` baust du das Windows-Setup und das Blender-Add-on. Für das Add-on allein genügt `py -3.12 packaging/build.py --addon`.

[Roadmap](ROADMAP.md) · [Architektur](docs/architecture.md) · [Dateiformate](docs/format) · [Tests im GIANTS Editor](docs/ge-tests.md)

## Quellcode und Lizenz

Du kannst den Code einsehen, für nichtkommerzielle Projekte anpassen und deine Änderungen weitergeben. Für den eigenen Code von Better GE gilt die [PolyForm Noncommercial License 1.0.0](https://spdx.org/licenses/PolyForm-Noncommercial-1.0.0.html). Gib bei der Weitergabe den Lizenztext oder dessen URL und den vollständigen Urheberhinweis auf **maxbtw0** aus der [LICENSE](LICENSE) mit.

Better GE ist ein unabhängiges Community-Projekt. Die Rechte an Spielinhalten und Drittanbieterkomponenten bleiben bei den jeweiligen Rechteinhabern.
