# Better GE

**Ein eigenständiger 3D-Editor für den Landwirtschafts-Simulator 25.** Er ersetzt den GIANTS Editor für alle I3Ds: Maps, Fahrzeuge, Gebäude, Geräte und andere Objekte. Better GE verbindet den vertrauten Aufbau des GIANTS Editors mit einer tiefen Blender-Integration und einer offenen Python-API für eigene Werkzeuge.

**Windows** · [Schnellstart](#schnellstart) · [Blender-Bridge](#blender-bridge) · [Werkzeuge](#werkzeuge) · [Python-API](#python-api) · [Ladezeiten](#ladezeiten)

![Die US-Map aus FS25 in Better GE. Links der Scenegraph, in der Mitte der Ort mit Wasserturm und unten der Asset Browser.](docs/images/better-ge.png)

## Blender-Bridge

**Einen Fendt in Blender umlackieren, ohne das Fahrzeug neu aufzubauen.**

Beim Fendt 700 Vario hängen viele bewegliche Teile an gemeinsamen Meshes. Welche Vertices zu welchem Bauteil gehören, wie sich Schläuche beim Bewegen verformen und welcher Lack auf der Haube liegt, steckt in den GIANTS-spezifischen Fahrzeugdaten. Bei einem Umweg über ein allgemeines 3D-Austauschformat können diese Zuordnungen verloren gehen.

Better GE behält die ursprüngliche I3D-Szene geöffnet. Die Bridge vergleicht den Stand aus Blender mit dem Ausgangszustand und zeigt dir vor dem Übernehmen, was sich geändert hat.

[![Demo der Blender-Bridge am Fendt 700 Vario. Das grüne Fahrzeug wird in Blender rot lackiert und an Better GE zurückgesendet.](docs/images/fendt-bridge.gif)](docs/images/fendt-bridge.mp4)

[Demo als MP4 ansehen · 15 Sekunden](docs/images/fendt-bridge.mp4)

**Das Ergebnis am Fendt aus dem Basisspiel** · Von 76 Meshes sind vier Merged Meshes und drei gewichtete Skinned Meshes. Nach dem Lackwechsel war die gesamte `.i3d.shapes` **bytegleich mit dem Original**. In der I3D änderte sich genau eine Zeile, der Farbparameter `colorScale` von `vario700_mainChassis_mat`.

| Was du in Blender bearbeitest | Was die Bridge übernimmt |
| --- | --- |
| **Merged Meshes** | Du bearbeitest die Geometrie in ihrer sichtbaren Position. Die Bridge rechnet geänderte Vertices beim Zurücksenden in das lokale Koordinatensystem des jeweiligen Bones zurück. |
| **Skinned Meshes** | Bone-Zuordnungen und Gewichte stehen als Vertex-Gruppen zur Verfügung. Mit der Armature-Vorschau kannst du Verformungen in Blender prüfen. |
| **Materialien** | Das Add-on macht GIANTS-Shader, Variationen, Parameter, Texturen und Slot-Namen zugänglich. Beim reinen Farbwechsel bleiben die übrigen Materialeigenschaften erhalten. |
| **Szenenstruktur** | Du kannst Objekte kopieren, umhängen oder neu anlegen. Eine unveränderte Kopie teilt sich weiterhin die Geometrie mit dem Original. |

### So probierst du es aus

1. Öffne eine Kopie deiner Fahrzeug-I3D in Better GE und wähle **Datei → In Blender öffnen**. Für ein einzelnes Bauteil gibt es **Auswahl in Blender öffnen**.
2. Bearbeite das Fahrzeug in Blender. In der Seitenleiste findest du unter **Better GE** die GIANTS-Attribute und Materialien. Das Add-on wird beim Start mitgeladen.
3. Klicke auf **An Better GE senden**. Prüfe die Änderungsliste im Editor und wähle **Übernehmen**. Die gesamte Übernahme lässt sich mit einem Undo rückgängig machen.

Du kannst aus derselben Blender-Sitzung mehrfach senden. Die Materialvorschau in Blender nähert die GIANTS-Shader an. Prüfe das endgültige Aussehen im Spiel.

[Technik und Grenzen der Bridge](docs/format/blender-bridge.md) · [Tests mit dem Fendt 700 Vario](crates/bridge/tests/vario.rs)

## Werkzeuge

### Fahrzeuge und Mods

- **FS22 → FS25** · Der Konverter übersetzt die alten `colorMat`-Belegungen des Fahrzeugshaders automatisch in passende FS25-Material-Presets. Dabei berücksichtigt er die UV-Belegung des Meshes. Unsichere Zuordnungen markiert er im Protokoll. Das Ergebnis landet in einem neuen Mod-Ordner. [Konvertierung im Detail](docs/fs22-konverter.md)
- **Neuer Mod aus Spielinhalt** · Wähle ein Fahrzeug oder Gebäude aus dem Basisspiel. Better GE legt den Mod-Ordner mit `modDesc.xml`, Icon, Objekt-XML und I3D an. Texturen kannst du lokal mitnehmen.
- **Materialbearbeitung** · Finde Materialien nach Name, ID oder Shader, prüfe ihre Verwendung und ersetze mehrere Materialien in einem Durchgang.
- **Mesh-Viewer** · Vergleiche Geometrie und UVs in der 3D- und UV-Ansicht. Untersuche einzelne Subsets, Normalen und Vertex-Daten direkt im Editor.

### Maps und Straßenbau

- **Road Toolkit** · Zeichne den Straßenverlauf als Spline und passe Breite, Belag und Markierungen in der Live-Vorschau an. Ergänze Abbiegestreifen, T- und X-Kreuzungen, Kreisverkehre, Gehwege und Leitplanken. Beim Generieren kannst du das Gelände an die Fahrbahn anpassen.
- **Asset Browser** · Durchsuche Basisspiel, Mod und eigene Ordner mit Vorschaubildern. Ziehe Modelle direkt in die Szene und speichere ganze Objektgruppen als wiederverwendbare Prefabs.
- **Terrain und Vegetation** · Forme das Gelände, male Bodentexturen und Vegetation oder passe den Boden entlang einer Spline an. So folgt beispielsweise ein Feldweg dem Gelände und bekommt einen passenden Grünstreifen.
- **Field Toolkit** · Zeichne Feldgrenzen, bearbeite Punkte und lege die Startfrucht fest. Die Feldansicht lässt sich für die Arbeit an der restlichen Map ausblenden.
- **Map-Prüfung** · Findet schwebende Bäume und Decals, einen fehlenden Startpunkt, Fehler an Verkehrs-Splines und Parkplätzen sowie ungültige Rigid Bodies. Ein Klick zeigt die Stelle.

### Gebäude und platzierbare Objekte

Das **Placeable Toolkit** verbindet die Gebäude-I3D mit der zugehörigen XML. Nimm die Bewegung eines Hallentors als Keyframes auf, weise Trigger und Sounds zu und spiele die Animation direkt im Editor ab. Aus ausgewählten Punkten kannst du Bereiche zum Freiräumen und Einebnen sowie Innenbereiche anlegen.

Ein Modell aus dem Asset Browser allein ist noch kein funktionsfähiges Placeable. Das Fenster **Placeables der Map** setzt ein Gebäude mit `uniqueId` und dem passenden Eintrag in der `placeables.xml`, prüft alle Einträge und bearbeitet die Baugrenze.

## Python-API

**Schreib dir die Werkzeuge, die dir beim Modden fehlen.** Die offene Python-API gibt dir Zugriff auf den Scenegraph, Transformationen, Materialien, Splines, Terrain, Felder und Assets. Du kannst einen Befehl in der Python-Konsole ausprobieren oder ein eigenes Werkzeug mit Fenster, Eingabefeldern und Live-Vorschau ins Skriptmenü einbauen.

Der Lackwechsel aus der Demo geht auch direkt in der Python-Konsole von Better GE. Öffne dazu die I3D des Fendt 700 Vario und führe dieses Beispiel aus.

```python
import betterGE as ge

for material_id, name in ge.getMaterials():
    if name == "vario700_mainChassis_mat":
        ge.setMaterialParameter(material_id, "colorScale", "0.78 0.045 0.012")
        print(f"{name} auf Rot gesetzt")
        break
else:
    print("Kein passendes Fendt-Material gefunden")
```

Speichere eigene Python-Dateien im Ordner `scripts/` neben der EXE. Sie erscheinen unter **Skripte → Nutzerskripte**. Unterordner werden zu Untermenüs. Bearbeiten kannst du sie direkt im **Script Editor** (**Skripte → Script Editor öffnen**) mit Syntaxprüfung und Vervollständigung. Änderungen an der Szene fasst Better GE pro Skriptlauf zu einem Undo-Schritt zusammen.

Die mitgelieferten Werkzeuge nutzen dieselbe API. Schau dir an, wie sie [Objekte entlang einer Spline verteilen](crates/scripting/scripts/Splines/place_objects_along_spline.py), [Zäune und Stromleitungen spannen](crates/scripting/scripts/Splines/fence_and_power_line.py) oder [entlang einer Spline malen](crates/scripting/scripts/Splines/paint_by_spline.py).

> **Achtung:** Python-Skripte führen Code auf deinem PC aus und können Dateien ändern oder löschen. Dadurch kann es zu Datenverlust kommen. Führe nur Skripte aus, denen du vertraust, und sichere deine Mods. Der eingebaute Schutz (**Einstellungen → Skripte & MCP**) beschränkt Skripte auf den Mod der offenen I3D und freigegebene Ordner, ist aber keine vollständige Absicherung.

### KI-Programme (MCP)

**Ohne Editorfenster** startet `betterGE.exe --headless --mcp --root "D:\Mods"` einen eigenständigen Server für I3Ds, Mod-Ordner und ZIPs. Mit `--write` kann die KI Szenenknoten bearbeiten und das Ergebnis als neue Datei exportieren. Die [Anleitung für Headless-Modus und CLI](docs/headless.md) zeigt die Einrichtung, Werkzeuge und Grenzen.

Mit `--render` erhält die KI eine eigene Kamera pro Dokument. Sie kann mit `visible_objects` die sichtbaren Knoten abrufen, mit `screenshot` bis zu sechs Ziele farblich unterscheiden und mit `pick_pixel` Weltposition und Objekt-ID ermitteln. Eine Kartenübersicht erzeugt auch `betterGE.exe --headless render map.i3d --overview --size 2048x2048 --output karte.png`.

Für wiederholte Aufnahmen hält `betterGE.exe --headless start --session hof --root "D:\Mods"` die Szene nach dem Öffnen im Speicher. CLI und MCP teilen sich Kamera, Dokumente und Undo. Die [Anleitung zur Sitzung](docs/headless.md#dauerhafte-sitzung) zeigt auch die Umgebungssuche, automatische Kamerawahl und Vorher-Nachher-Bilder. Eine farbige Objektkarte entsteht mit einem Aufruf von `betterGE.exe --headless render map.i3d --overview --object-map --output objekte.png`.

FS22-Mods konvertiert `betterGE.exe --headless convert FS22_Hof.zip --output FS25_Hof.zip` ohne Editorfenster. Mit `--dry-run` siehst du vorher alle Entscheidungen, bei Maps auch die Zuordnung der Texturen und Pflanzen. [So gibst du eigene Entscheidungen vor](docs/headless.md#fs22-mod-konvertieren).

Mit `--write --python` bietet der Server die Kamerawerkzeuge sowie `api_reference` und `run_python` an. Ein lokales Skript läuft auch direkt mit `betterGE.exe --headless run prüfung.py --input "D:\Mods\FS25_Hof.zip"`. Ohne `--output` werden die Änderungen beim Beenden verworfen. Aktiviere Python nur für vertrauenswürdige Skripte und Clients.

**Mit geöffnetem Editor**

Claude Code, Claude Desktop und andere Programme mit MCP können über die Python-API an der offenen I3D arbeiten. Schalte den Server unter **Einstellungen → Skripte & MCP** ein und kopiere dort den Befehl zum Einrichten. Better GE muss dabei laufen.

> **Achtung:** Die KI kann damit Code in Better GE ausführen, die I3D ändern und Dateien im Mod-Ordner überschreiben oder löschen. Lege vorher eine Sicherung an. Jeder Aufruf ist ein Undo-Schritt, Änderungen an Dateien nimmt Strg+Z aber nicht zurück.

[API im Quellcode](crates/scripting/src/api.rs) · [Funktionen nach Themen](crates/scripting/src/api) · [Alle Standardskripte](crates/scripting/scripts)

## Ladezeiten

Wir haben die **originale US-Map** und den **Fendt 700 Vario** direkt aus derselben FS25-Installation geöffnet. Auf dem Testrechner meldete Better GE für die Map rund zehn Sekunden bis zur vollständigen Ressourcenbereitschaft. Beim kleinen Fahrzeug fiel die vom GIANTS Editor gemeldete Ladezeit deutlich kürzer aus.

![US-Map und Fendt 700 Vario. Better GE meldete 10,57 und 4,76 Sekunden bis zur Ressourcenbereitschaft. Der GIANTS Editor meldete 22,54 und 0,27 Sekunden für die I3D.](docs/images/ladezeiten.svg)

**Die Timer messen unterschiedliche Abschnitte.** Better GE wartet auch auf Texturen und GPU-Ressourcen. Der GIANTS Editor protokolliert eine Zeit für die jeweilige Haupt-I3D. Aus diesen Werten lässt sich kein exakter Geschwindigkeitsfaktor für den kompletten Programmstart ableiten.

<details>
<summary>Messwerte, Hardware und Testbedingungen</summary>

| Datei aus dem Basisspiel | Better GE · Ressourcen bereit | GIANTS Editor 10.0.14 · I3D-Log |
| --- | ---: | ---: |
| `data/maps/mapUS/mapUS.i3d` | 10,571 s | 22,540 s |
| `data/vehicles/fendt/vario700/vario700.i3d` | 4,757 s | 0,274 s |

- Windows, Intel Core i5-12600KF, NVIDIA GeForce RTX 3070 und 32 GB RAM. Beide Dateien wurden jeweils in einem neuen Prozess geöffnet, zuerst im GIANTS Editor. Die Caches wurden nicht geleert.
- Better GE lief als Release-Build mit `--bench 2`. Die zwei Sekunden für die anschließende FPS-Messung sind in den Ladezeiten nicht enthalten. Ein Kontrolllauf mit ausführlichem Log ergab 9,942 s für die Map und 4,839 s für den Fendt.
- Der Kontrolllauf lud 516 Referenzdateien der Map und sechs des Fahrzeugs ohne fehlende Referenzen. Bei einigen Shadern der Map kam die Standardvorschau zum Einsatz.
- Ein separater erster Versuch mit `--background` ergab 86,531 s und 12,330 s. Während des Versuchs lief zeitweise ein Compiler. Das Diagramm zeigt die regulären Fensterstarts. Die Ursache der Abweichung ist ungeklärt.
- Die Werte sind Einzelmessungen. Die Zeit vom Doppelklick bis zur ersten möglichen Bearbeitung wurde nicht separat gemessen.

</details>

## Schnellstart

1. Sobald das erste Windows-Release verfügbar ist, lade unter **Releases** die Datei `betterGE-Setup.exe` herunter und starte sie. Das Setup bringt Python und die benötigten Shader-Bibliotheken mit.
2. Starte **Better GE** und prüfe in den Einstellungen den Pfad zu deiner FS25-Installation. Darüber findet der Editor die Dateien hinter `$data`.
3. Öffne eine eigene I3D über **Datei → Öffnen** oder erstelle mit **Datei → Neuer Mod aus Spielinhalt** eine Arbeitskopie eines Fahrzeugs oder Gebäudes.

Blender brauchst du nur für die Bridge. Falls Better GE die Installation nicht automatisch erkennt, kannst du den Pfad unter **Einstellungen → Blender** hinterlegen.

> **Entwicklungsstand** · Arbeite mit Kopien deiner Mods und prüfe das Ergebnis im GIANTS Editor und im Spiel. Besonders bei konvertierten Materialien, Straßenverkehr und Reifenspuren stehen weitere Tests aus.

<details>
<summary>Für Entwickler · Better GE selbst kompilieren</summary>

Unter Windows benötigst du Rust mit Cargo, die C++-Buildtools für MSVC und Python 3.12. Beim Start muss Windows die `python3.dll` finden.

```powershell
cargo build --release -p app
cargo run --release -p app -- "C:\Mods\MeinHof\map.i3d"
```

Mit NSIS und den weiteren [Build-Voraussetzungen](packaging/build.py) erzeugt `py -3.12 packaging/build.py` das Setup und das Blender-Add-on. Für das Add-on allein genügt `py -3.12 packaging/build.py --addon`.

[Architektur](docs/architecture.md) · [Dateiformate](docs/format) · [Roadmap](ROADMAP.md) · [Tests im GIANTS Editor](docs/ge-tests.md)

</details>

## Quellcode und Lizenz

Better GE ist ein unabhängiges Community-Projekt von **maxbtw0**. Der Quellcode ist öffentlich einsehbar. Du darfst ihn für nichtkommerzielle Projekte anpassen und unter den Bedingungen der [PolyForm Noncommercial License 1.0.0](https://spdx.org/licenses/PolyForm-Noncommercial-1.0.0.html) weitergeben. Gib dabei den Lizenztext oder dessen URL und den vollständigen Urheberhinweis aus der [LICENSE](LICENSE) mit.

Die Rechte an Spielinhalten und Drittanbieterkomponenten bleiben bei den jeweiligen Rechteinhabern.
