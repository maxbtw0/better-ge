# Better GE

**Der schnelle Ersatz für den GIANTS Editor.** Better GE öffnet, bearbeitet und speichert die I3D-Dateien des Landwirtschafts-Simulators 25: Fahrzeuge, Geräte, Gebäude und ganze Maps. Dazu kommen Werkzeuge, für die du sonst mehrere Programme brauchst.

### Better GE 0.9 Beta für Windows

[Installer herunterladen](https://github.com/maxbtw0/better-ge/releases/download/v0.9.0-beta/betterGE-Setup.exe) · [Release und weitere Downloads](https://github.com/maxbtw0/better-ge/releases/tag/v0.9.0-beta) · [Installationsanleitung](#installation-und-erster-start)

Deutsch und Englisch · kostenlos auch für kommerzielle Projekte

![Der Fendt 700 Vario in Better GE. Rechts stellt die Config-Vorschau Motor, Reifen und Ausstattung ein, das Modell zeigt das Ergebnis sofort.](docs/images/vario700.png)

[Tempo](#tempo) · [Stärken](#stärken) · [Schwächen](#was-noch-nicht-rund-läuft) · [Fehler oder Anregungen?](#fehler-oder-anregungen) · [Für Entwickler](#für-entwickler)

## Tempo

Traktor öffnen, Farbe ändern, speichern, fertig. Better GE hat den Fendt 700 Vario in **unter einer Sekunde** auf dem Bildschirm. Die komplette US-Map steht nach gut sieben Sekunden, im GIANTS Editor dauert das über eine halbe Minute.

![Balkendiagramm. Fendt 700 Vario: Better GE 0,9 Sekunden, GIANTS Editor 5,2 Sekunden. US-Map: Better GE 7,3 Sekunden, GIANTS Editor 32,2 Sekunden.](docs/images/ladezeiten.svg)

<details>
<summary>So wurde gemessen</summary>

Beide Programme öffnen dieselbe Originaldatei aus dem Spiel in einem neuen Prozess, abwechselnd und mit derselben Uhr. Ein Skript fotografiert dabei laufend das Fenster. Die Zeit endet, wenn sich die 3D-Ansicht nicht mehr sichtbar ändert. Bei Better GE müssen zusätzlich alle Texturen und Shader geladen sein.

| Datei | Läufe je Programm | Better GE | GIANTS Editor 10.0.14 |
| --- | ---: | ---: | ---: |
| `vario700.i3d` | 5 | **0,91 s** (0,88 bis 0,92) | 5,24 s (5,18 bis 5,75) |
| `mapUS.i3d` | 3 | **7,30 s** (6,77 bis 7,55) | 32,21 s (31,96 bis 32,99) |

- Angegeben ist der Median, in Klammern der schnellste und der langsamste Lauf.
- Gemessen am 30.12.2026 auf einem PC mit Intel Core i5-12600KF, GeForce RTX 3070 und 32 GB RAM. Beide Programme hatten die Dateien vorher schon einmal geöffnet.
- **Der erste Start nach einer Installation oder einem Update dauert länger**, weil Better GE dann die Shader vorbereitet. Beim Vario waren es einmalig 11,5 s.
- Nach dem Laden lief die Startansicht der US-Map mit rund 57 Bildern pro Sekunde und der Vario mit rund 570, jeweils ohne VSync.

Nachmessen kannst du mit [`scripts/bench_load.py`](scripts/bench_load.py).

</details>

## Stärken

### Fahrzeuge so sehen, wie der Shop sie zeigt

Das Spiel ergänzt viele Traktorräder erst aus der Fahrzeugkonfiguration. Unter **Fenster → Fahrzeug → Config-Vorschau** siehst du diese Räder samt Verbindungsringen bei Zwillingsreifen direkt am offenen Modell. Sobald du eine Variante wählst, schaltet sich die Live-Vorschau ein. Die Liste verwendet die Bezeichnungen aus dem Mod und hinterlegte Spieltexte. Bei den Farbgruppen kannst du eine Standardfarbe wählen oder eine eigene mischen.

Mit **In Icons öffnen** übernimmst du die Auswahl für ein **Shop-Bild** mit transparentem Hintergrund. Better GE kann auch Shop-Bilder für mehrere Einträge oder eine 360°-Serie rendern. [Anleitung zur Config-Vorschau und zum Export](docs/format/icons.md#fenster--fahrzeug--config-vorschau)

![Das Fenster „Icons“ mit dem fertigen Shop-Bild des Fendt 700 Vario auf transparentem Hintergrund.](docs/images/shop-bild.png)

### Materialien ohne Rätselraten

Du siehst jedes Material mit Vorschaukugel, Name und ID und änderst Lack, Texturen und Shader-Werte direkt am Modell. **Ersetzen durch…** tauscht ein Material aus, auf Wunsch mehrere auf einmal. Presets bringen die GIANTS-Lacke mit, eigene speicherst du dazu.

![Das Material-Fenster mit den 16 Materialien der Karosserie des Fendt 700 Vario.](docs/images/material.png)

### Blender und zurück, ohne etwas zu verlieren

Mit **Datei → In Blender öffnen** landet das Fahrzeug samt Materialien und Bones in Blender. Dort bearbeitest du das Mesh wie gewohnt. Hier bekommt die halbe Motorhaube ein anderes Material:

![Fendt 700 Vario in Blender: Die linke Hälfte der Motorhaube ist ausgewählt, rechts das Panel von Better GE.](docs/images/blender-auswahl.png)

**Send to Better GE** schickt die Änderungen zurück. Du siehst vorher genau, was sich ändert, und hinterher reicht ein einziges Undo:

| 1. Änderungen prüfen | 2. Übernehmen |
|---|---|
| ![Änderungsliste in Better GE: 1474 Dreiecke bekommen ein anderes Material.](docs/images/blender-liste.png) | ![Der Vario in Better GE mit halb roter, halb grüner Motorhaube.](docs/images/blender-ergebnis.png) |

Geändert werden nur diese 1474 Dreiecke. Alles andere bleibt, wie es war, auch bewegliche Teile, die sich ein gemeinsames Mesh teilen.

### Werkzeuge für die ganze Map

- **Road Toolkit** · Straßen als Linie zeichnen, mit Kreuzungen, Kreisverkehren, Markierungen, Gehwegen und Leitplanken. Das Gelände passt sich beim Generieren an.
- **Field Toolkit** · Felder zeichnen, Punkte verschieben, Startfrucht festlegen.
- **Terrain und Vegetation** · Höhe, Bodentexturen und Pflanzen malen oder nach Regeln verteilen lassen.
- **Placeable Toolkit** · Tore und Türen animieren und im Editor abspielen, dazu Trigger, Sounds und Lichter.
- **Asset Browser** · Spielinhalte und eigene Modelle mit Vorschaubild suchen und in die Szene ziehen. GLB, glTF, FBX und OBJ lassen sich direkt importieren.

### Automatisieren, was dich nervt

Über 200 Funktionen stehen in **Python** bereit, mit Konsole, Script Editor und eigenen Fenstern. So wird der offene Vario rot:

```python
import betterGE as ge

for material_id, name in ge.getMaterials():
    if name == "vario700_mainChassis_mat":
        ge.setMaterialParameter(material_id, "colorScale", "0.78 0.045 0.012")
```

Jeder Lauf ist ein Undo-Schritt. Über **MCP** können auch KI-Programme wie Claude mitarbeiten, und mit `--headless` läuft Better GE ganz [ohne Fenster](docs/headless.md).

> [!WARNING]
> Skripte und KI-Programme können Dateien deiner Mods ändern oder löschen, und das nimmt Strg+Z nicht zurück. Führe nur Code aus, dem du vertraust, und lege vorher eine Sicherung an.

## Was noch nicht rund läuft

Better GE ist in Entwicklung. Arbeite mit Kopien deiner Mods und prüfe das Ergebnis im Spiel. Das sind die größten Baustellen:

- **Der Konverter FS22 → FS25 ist nicht ausgereift.** Er nimmt dir viel Handarbeit ab, liefert aber nicht immer einen fertigen Mod. In einer Testsammlung aus 52 Mods blieben zuletzt (23.12.2026) bei neun Punkte offen, die du selbst entscheiden musst. Auch ein Protokoll ohne Befund ersetzt keinen Spieltest. Eigene Lua-Skripte schreibt er nicht um, und die Konvertierung ganzer Maps ist noch neu. [Mehr zum Konverter](docs/fs22-konverter.md)
- **Das Bild gleicht dem Spiel nicht in allem.** Lack, Glas und Licht liegen nah am GIANTS Editor, viele Spezialshader sind aber noch nicht verglichen. Es fehlen Partikel, Wind in Gras und Feldfrüchten und die Wassersimulation.
- **Lua-Skripte des GIANTS Editors laufen nicht.** Viele bekannte Helfer sind als Python-Werkzeug schon eingebaut, deine eigenen musst du übertragen.
- **Manche Fenster fehlen noch**, zum Beispiel für Partikel und Nachbearbeitungseffekte.

Was als Nächstes kommt, steht in der [Roadmap](ROADMAP.md).

## Installation und erster Start

1. Lade `betterGE-Setup.exe` herunter und öffne die Datei. [Windows-Installer für 0.9 Beta](https://github.com/maxbtw0/better-ge/releases/download/v0.9.0-beta/betterGE-Setup.exe)
2. Wähle im Setup Sprache, Installationsordner und Verknüpfungen. Falls Blender installiert ist, kannst du das Add-on dort gleich mit einrichten.
3. Klicke auf **Installieren** und starte Better GE nach dem Setup. Python und die DirectX-Compilerdateien bringt der Installer mit.
4. Prüfe unter **Bearbeiten → Einstellungen → Pfade**, ob der Installationsordner von Landwirtschafts-Simulator 25 erkannt wurde. Trage ihn bei Bedarf ein.
5. Öffne deine I3D über **Datei → Öffnen**. Mit **Datei → Neuer Mod aus Spielinhalt** kannst du stattdessen eine Arbeitskopie eines Fahrzeugs oder Gebäudes anlegen und als eigenen Mod bearbeiten.

Weitere Anleitungen findest du in der [Menüübersicht](docs/menue-uebersicht.md), bei der [Config-Vorschau und dem Shop-Bild-Export](docs/format/icons.md#fenster--fahrzeug--config-vorschau) und beim [FS22-Konverter](docs/fs22-konverter.md).

## Fehler oder Anregungen?

Schreib ein [Issue](../../issues), am besten eins pro Thema. Bei einem Fehler helfen diese Angaben:

- Was hast du gemacht, was ist passiert und was hättest du erwartet?
- Um welche Datei oder welchen Mod geht es?
- Die Log-Datei über **Hilfe → Log-Datei anzeigen**, nach einem Absturz auch den Absturzbericht

Schau vor dem Hochladen kurz in die Dateien, denn darin stehen Pfade von deinem PC, oft auch mit deinem Windows-Namen.

## Logs und eigene Dateien

Die Ordner öffnest du, indem du den Pfad in die Adresszeile des Explorers kopierst:

| Was | Wo |
|---|---|
| Logs der letzten 20 Starts | `%LOCALAPPDATA%\betterGE\logs` |
| Absturzberichte | `%LOCALAPPDATA%\betterGE\crash` |
| Austausch mit Blender | `%LOCALAPPDATA%\betterGE\blender` |
| Eigene Modelle für den Asset Browser | `%APPDATA%\Better GE\assets` |
| Eigene Python-Skripte | `%APPDATA%\Better GE\scripts` |
| Eigene Symbole für die Werkzeugleiste | `%APPDATA%\Better GE\icons` |
| Einstellungen | `%APPDATA%\Better GE\config.ron` |
| Eigene Material-Presets | `%APPDATA%\Better GE\material_presets.ron` |

Den Ordner für eigene Modelle kannst du im Asset Browser unter **Ordner → Ordner wählen…** ändern. Das Protokoll einer Konvertierung liegt neben dem fertigen Mod und endet auf `.conversion.log`.

## Für Entwickler

Better GE ist in Rust geschrieben und rendert mit wgpu über DirectX 12 oder Vulkan. Zum Bauen brauchst du Windows, Rust, die C++-Buildtools für MSVC und Python 3.12.

```powershell
cargo run --release -p app -- "C:\Mods\MeinMod\fahrzeug.i3d"
```

`py -3.12 packaging/build.py` baut zusätzlich den Installer und das Blender-Add-on nach `dist/`.

[Architektur](docs/architecture.md) · [Dateiformate](docs/format) · [Python-API](crates/scripting/src/api.rs) · [Blender-Bridge](docs/format/blender-bridge.md) · [Tests im GIANTS Editor](docs/ge-tests.md) · [Roadmap](ROADMAP.md)

## Danke

Ohne diese Projekte gäbe es Better GE so nicht:

- [I3DShapesTool](https://github.com/Donkie/I3DShapesTool) von Donkie · Entschlüsselung und Aufbau der `.i3d.shapes`, die Schlüsseltabelle stammt von dort
- [blender-i3d-importer](https://github.com/nadine-brinkmann/blender-i3d-importer) von nadine-brinkmann · Wissen über die neueren Shapes-Versionen des FS25
- [I3D-Blender-Addon](https://github.com/StjerneIdioten/I3D-Blender-Addon) von StjerneIdioten · Wissen über die Attribute der I3D
- [grleconvert](https://github.com/Paint-a-Farm/grleconvert) von Paint-a-Farm · Wissen über GRLE- und GDM-Dateien
- [I3dShapes](https://github.com/VirRus77/I3dShapes) von VirRus77 · frühe Beschreibungen des Shapes-Formats
- [Bullet](https://github.com/bulletphysics/bullet3) und [Recast](https://github.com/recastnavigation/recastnavigation) · Vorlage für Kollisionen und Navigationsmeshes

## Lizenz

Better GE ist ein unabhängiges Community-Projekt von **maxbtw0** und gehört nicht zu GIANTS Software. Du darfst Better GE kostenlos herunterladen, auch für bezahlte Aufträge nutzen, den Code ändern und das Programm kostenlos weitergeben. Lege bei der Weitergabe die [Lizenz mit dem Urheberhinweis](LICENSE) bei.

Wenn du einen Fork veröffentlichst oder eine veränderte Version weitergibst, stelle den vollständigen Quellcode deiner Version öffentlich und kostenlos unter derselben Lizenz bereit. Verlinke ihn bei EXE-Downloads und nenne **maxbtw0** in der README oder in der mitgelieferten Dokumentation als ursprünglichen Autor von Better GE.

Der Verkauf des Quellcodes, der EXE und veränderter Versionen ist **maxbtw0** vorbehalten. Das gilt auch für die Weitergabe in kostenpflichtigen Paketen.

Die Rechte an Spielinhalten und Drittanbieterkomponenten bleiben bei den jeweiligen Inhabern.
