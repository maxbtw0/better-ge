# Better GE ohne Editorfenster

Die Release-EXE öffnet mit `--headless` keine Oberfläche. Nur die Kamerawerkzeuge und der CLI-Befehl `render` benötigen eine wgpu-kompatible GPU. Nur die Ausführung eines Skripts startet den Python-Interpreter. Die installierte Version bringt die passende Python-Laufzeit mit. Bei einer portablen Version die EXE zusammen mit den Bibliotheken und dem Ordner `betterGE-python` verwenden. Der Aufruf `--mcp` allein verbindet sich weiterhin mit dem geöffneten Editor.

## CLI in PowerShell

```powershell
$ge = ".\dist\betterGE.exe"
& $ge --headless info "D:\Mods\FS25_Hof.zip" | ConvertFrom-Json
& $ge --headless find "D:\Mods\FS25_Hof.zip" --scene "hof.i3d" --name "Tor" --limit 10 | ConvertFrom-Json
& $ge --headless check "D:\Mods\FS25_Hof.zip" --scene "hof.i3d" | ConvertFrom-Json
```

Als Eingabe funktionieren eine einzelne I3D, ein Mod-Ordner, dessen `modDesc.xml` oder ein ZIP mit `modDesc.xml` auf der obersten Ebene. Bei mehreren Szenen zeigt `info` die verfügbaren Pfade. Für weitere Befehle mit `--scene` den genauen Pfad aus dieser Liste angeben. Bei Ordnern trennt `/` die Verzeichnisse. Die Ausgabe ist JSON auf stdout. Bei einem Aufruffehler steht der Fehler als JSON auf stderr und der Prozess endet mit Code 2. Prüfberichte mit Befunden haben Exitcode 0.

### Beispiel für edits.json

```json
[
  { "node": 42, "name": "Einfahrt", "translation": [10, 0, 20], "rotation": [0, 90, 0] },
  { "createGroup": "Tor links", "parent": 42, "visible": true }
]
```

Für die CLI die numerische `nodeId` aus `find` verwenden. Die 42 im Beispiel durch die ID der Szene ersetzen. Positionen in Metern, Drehwinkel in Grad, Y nach oben. Position, Drehung und Skalierung sind lokale absolute Werte. Nicht angegebene Eigenschaften bleiben erhalten. Die Datei enthält ein Array mit 1 bis 1.000 Änderungen in Ausführungsreihenfolge.

```powershell
& $ge --headless edit "D:\Mods\FS25_Hof.zip" --scene "hof.i3d" --patch edits.json --dry-run | ConvertFrom-Json
& $ge --headless edit "D:\Mods\FS25_Hof.zip" --scene "hof.i3d" --patch edits.json --output "D:\Mods\FS25_Hof_neu.zip" | ConvertFrom-Json
```

## Dauerhafte Sitzung

Für mehrere Bilder oder Bearbeitungsschritte die Szene einmal öffnen. Der Server bleibt nach dem CLI-Aufruf oder dem Trennen eines MCP-Clients aktiv. Das Beispiel verwendet die Referenzmap im Projektordner im Lesemodus.

```powershell
$ge = ".\dist\betterGE.exe"
$s = @("--headless", "--session", "bruecken")
& $ge @s start --root .
& $ge @s open mapUS.i3d --region "-250,-150,200"
& $ge @s nearby --node 185662 --radius 180 --category bridge --ungrouped
& $ge @s relationships --node 185805 --radius 45
& $ge @s render --node 185662 --auto-view --output bruecke.png
& $ge @s render --node 185805 --views 4 --output zweite.png
& $ge @s render --semantic-map --overview --output umgebung.png
& $ge @s region --region all
& $ge @s render --overview --object-map --size 2048x2048 --output objekte.png
& $ge @s status
& $ge @s stop
```

Mit `serve` läuft der Server im Vordergrund. Die Verbindung erfolgt lokal über Loopback mit einem Sitzungsschlüssel im Benutzerprofil. Für MCP vor dem Stopp dieselbe EXE mit den Argumenten `["--headless","--session","bruecken","--mcp"]` eintragen. Alle verbundenen Clients teilen die beim Start gesetzten Zugriffsrechte, Dokumente, Kamera und Änderungshistorie. Bei mehreren Dokumenten die Nummer aus `status` mit `--document 1` angeben. `close` schließt ein Dokument. `stop` beendet die Sitzung. Bei nicht exportierten Änderungen erfordern beide Befehle einen vorherigen Export oder ausdrücklich `--discard`.

Die GPU hält die zuletzt verwendete Szene und die letzte Ansicht im Speicher. Die erste Aufnahme lädt u. a. Texturen und Referenzen. `assetsReused` zeigt die Wiederverwendung der Szenendaten an, `cached` beim Farbbild die Wiederverwendung desselben Bildes. Kameraänderungen, Bearbeitungen und Undo werden beim nächsten Bild berücksichtigt.

Mit `--region X,Z,Radius` beim Öffnen oder Rendern lässt sich der GPU-Aufbau begrenzen. MCP verwendet `open_document` oder `set_region` mit `"region":[-250,-150,200]`, zum Zurücksetzen `"region":null`. Ein Wechsel setzt Kamera und Vergleichsbild zurück. Die Auswahl prüft die Hüllkugeln der Meshes und die Ursprünge der externen Referenzen. Referenzen am Weltursprung bleiben für großflächige Inhalte wie Wasser erhalten. Ausgedehnte Referenzen mit anderem Ursprung außerhalb des Radius können fehlen. Bei Bedarf den Radius vergrößern. Dokument, Shapes-Quelldaten, Gelände und Bewuchs bleiben global verfügbar.

### Objekte in der Umgebung

`nearby` durchsucht das gesamte Dokument, auch hinter der Kamera und außerhalb der Renderregion. Ausgangspunkt ist ein Knoten oder eine Weltposition wie `--center "10,0,-15"`. Die Ergebnisse sind nach horizontalem Abstand der Ursprünge in Metern sortiert. `offsetXYZ` enthält auch den Höhenunterschied. Standardradius sind 100 m. Filter sind `--name` und `--category`. Mit `--ungrouped` erscheinen einzelne Bauteile. `relationships` ergänzt die übergeordneten Knoten, die gesperrte Gruppe, Felder am Ausgangspunkt und die Beziehung zu jedem Treffer. Die Abfragen beschreiben Hierarchie und Nähe. Sie prüfen keine Kollisionen.

### Vorher und nachher

```powershell
$s = @("--headless", "--session", "hof")
& $ge @s start --root "D:\Mods" --write
& $ge @s open FS25_Hof.zip --scene hof.i3d
& $ge @s render --node 42 --baseline --output vorher.png
& $ge @s edit --patch edits.json
& $ge @s render --compare --output unterschied.png
& $ge @s save --output FS25_Hof_neu.zip
& $ge @s stop
```

Pro Dokument speichert `--baseline` ein unmarkiertes Farbbild. `--compare` übernimmt dessen Kamera, Auflösung und Renderzeit. Pixel mit mehr als acht Stufen Unterschied in mindestens einem RGB-Kanal erscheinen rot und zählen zu `changedPixels`. Das schließt Schatten ein. Mit `undo` und `redo` lassen sich Bearbeitungsschritte vor dem Export prüfen.

## FS22-Mod konvertieren

Der Konverter des Editors läuft auch ohne Fenster, für Fahrzeuge, Gebäude und Maps. Eingabe ist ein FS22-Mod als Ordner, `modDesc.xml` oder ZIP. FS25 und FS22 müssen installiert sein. Die Pfade kommen aus den Einstellungen des Editors, sonst sucht Better GE die Steam-Installationen.

```powershell
& $ge --headless convert "D:\Mods\FS22_Hof.zip" --dry-run | Out-File plan.json -Encoding utf8
& $ge --headless convert "D:\Mods\FS22_Hof.zip" --output "D:\Mods\FS25_Hof.zip" | ConvertFrom-Json
& $ge --headless convert "D:\Mods\FS22_Hof.zip" --output "D:\Mods\FS25_Hof" --choices choices.json | ConvertFrom-Json
```

`--dry-run` rechnet die Konvertierung durch und schreibt keinen Mod. `--output` legt einen neuen Ordner oder, mit der Endung `.zip`, ein fertiges ZIP an. Der Name beginnt mit einem Buchstaben und enthält nur A–Z, a–z, Ziffern und `_`. Daneben entsteht der Bericht `FS25_Hof.conversion.log`. Bestehende Dateien und das Original bleiben unverändert.

| Feld der Antwort | Inhalt |
|---|---|
| `decisions` | Jede Rückfrage mit `id`, Antworten, Empfehlung (`recommended`) und gewählter Antwort (`answer`) |
| `terrain` | Je Map die Zuordnung der Bodentexturen und Pflanzen. `sure: false` hat kein eindeutiges Gegenstück. Die Vorschau nennt unter `textureTargets` und `plantTargets` alle Ziele. |
| `errors`, `checks` | Offene Fehler und Prüfhinweise. `total` ist die Anzahl, `items` enthält höchstens 100 Zeilen, der Bericht alle. |
| `replaced` | Fehlende Dateien, für die bereits das FS22-Original oder ein Ersatz im Mod liegt |
| `scripts`, `dependencies` | Eigene Lua-Dateien und benötigte andere Mods |

Ohne Vorgaben gilt überall die Empfehlung oder eine im Editor gemerkte Antwort. **Im Editor musst du die Zuordnung einer Map absegnen, hier nicht.** Bei Maps deshalb zuerst die Vorschau ansehen und Abweichungen in `choices.json` eintragen:

```json
{
  "answers": { "c8ca642cbf33d929": 1 },
  "maps": {
    "maps/map.i3d": {
      "region": "mapEU",
      "textures": { "gravelGrass": "GRAVEL · mapEU", "beachSandWet": "keep" },
      "plants": { "rye": "none" }
    }
  }
}
```

Eine Antwort ist die Nummer ab 0 oder ihr `label`. Die `id` bleibt bei unverändertem Mod gleich. `keep` behält das FS22-Original, `none` entfernt eine Pflanze. `region` (`mapEU`, `mapUS`, `mapAS`) erneuert zuerst alle Vorschläge der Map. Unbekannte Angaben brechen ab, bevor etwas geschrieben wird.

`--keep-scripts` lässt FS22-Lua aktiv, `--no-materials` lässt Materialien und Farben unverändert. Beides entspricht den Optionen im Editor. Die abschließende FS25-Prüfung der fertigen Dateien läuft nur bei der echten Konvertierung, ihre Befunde fehlen in der Vorschau. Ein Spieltest bleibt nötig.

In einer Sitzung funktioniert `convert` genauso, mit Pfaden relativ zu `--root`. Über MCP heißen die Werkzeuge `inspect_conversion` (Vorschau) und mit `--write` `convert_mod`. Was der Konverter im Einzelnen macht, steht in [FS22-Mods für FS25 konvertieren](fs22-konverter.md).

## Python-Skript ausführen

Ein Skript kann über die gemeinsame Python-API des Editors mit der Szene arbeiten. Dieses Beispiel setzt einen vorhandenen Knoten auf eine neue lokale Position und gibt den Namen aus.

```python
import betterGE as ge

if __name__ == "__main__":
    node = ge.findByName("Einfahrt")
    if node is None:
        raise ValueError("Keine Einfahrt gefunden")
    ge.setTranslation(node, 10, 0, 20)
    print(ge.getName(node), ge.getTranslation(node))
```

```powershell
& $ge --headless run .\einfahrt.py --input "D:\Mods\FS25_Hof.zip" --scene "hof.i3d" | ConvertFrom-Json
& $ge --headless run .\einfahrt.py --input "D:\Mods\FS25_Hof.zip" --scene "hof.i3d" --output "D:\Mods\FS25_Hof_neu.zip" --timeout 120 | ConvertFrom-Json
```

Der erste Aufruf testet die Änderungen im Speicher. Erst der zweite exportiert ein neues ZIP. `output` enthält die Textausgabe, `export.files` die neu geschriebenen oder ersetzten Einträge. Das Zeitlimit beträgt standardmäßig 60 Sekunden, wählbar von 1 bis 600. Aufrufe in nativem Code können erst nach ihrer Rückkehr unterbrochen werden.

## Eigenständiger MCP-Server

Der MCP-Client startet einen Prozess pro Sitzung und spricht JSON-RPC über stdin/stdout. Er braucht weder eine laufende Editorinstanz noch eine Freischaltung in den Editor-Einstellungen. Der Prozess öffnet keinen Netzwerkport. Beispiel für einen Client mit `mcpServers` in JSON, Pfade anpassen.

```json
{
  "mcpServers": {
    "better-ge-headless": {
      "command": "D:/BetterGE/betterGE.exe",
      "args": ["--headless", "--mcp", "--root", "D:/Mods", "--write", "--python"]
    }
  }
}
```

`--root` ist Pflicht. Wähle den kleinstmöglichen Arbeitsordner. Pfade sind relativ zu diesem Ordner oder absolut innerhalb des Ordners. Für reinen Lesezugriff beide Schalter `--write` und `--python` weglassen. Für die eingeschränkten Bearbeitungswerkzeuge genügt `--write`. Nur mit beiden Schaltern ist Python verfügbar. Beim Beenden gehen alle nicht exportierten Bearbeitungen verloren.

| Werkzeug | Beispiel für Argumente | Zweck |
|---|---|---|
| `list_projects` | `{}` | Unterordner, Mods, ZIPs und I3Ds finden. Mit `path` in einen Ordner wechseln. |
| `inspect_project` | `{"path":"FS25_Hof.zip"}` | Szenen und Mod-Metadaten lesen |
| `inspect_conversion` | `{"path":"FS22_Hof.zip"}` | Konvertierung eines FS22-Mods durchrechnen, ohne zu schreiben |
| `convert_mod` | `{"path":"FS22_Hof.zip","output":"FS25_Hof.zip","choices":{}}` | FS22-Mod als neuen FS25-Mod schreiben |
| `open_document` | `{"path":"FS25_Hof.zip","scene":"hof.i3d"}` | Dokument öffnen, zurückgegebene Nummer als `document` verwenden |
| `list_documents` | `{}` | Arbeitsordner, Schreibmodus und offene Dokumente anzeigen |
| `get_scene_summary` | `{"document":1}` | Knotentypen, Ressourcenanzahl und Änderungsstand |
| `find_nodes` | `{"document":1,"name":"Tor","tag":"TransformGroup"}` | Namensteile, Tag oder direkte Kinder von `parent` suchen |
| `get_node` | `{"document":1,"node":42}` | Attribute, lokale Transformation und Weltposition |
| `list_resources` | `{"document":1,"kind":"materials"}` | Materialien oder Dateien (`files`) suchen |
| `validate` | `{"document":1}` | Doppelte Knoten-IDs und ungültige Verweise auf Material- oder Datei-IDs an Szenenknoten finden |
| `api_reference` | `{"search":"getTerrainHeight"}` | Signaturen und Hilfe der gemeinsamen Python-API durchsuchen |
| `run_python` | `{"document":1,"code":"print(ge.getRootNodes())","timeout":30}` | Python im Kontext des geöffneten Dokuments ausführen |
| `edit_nodes` | `{"document":1,"edits":[{"node":42,"scale":[1,1,1]}],"dryRun":true}` | Änderungen gemeinsam anwenden oder probeweise ausführen |
| `undo`, `redo` | `{"document":1}` | Einen kompletten Stapel zurücknehmen oder wiederholen |
| `save_as` | `{"document":1,"output":"FS25_Hof_neu.zip"}` | Neue Datei exportieren |
| `close_document` | `{"document":1}` | Schließen. Mit `discard:true` unexportierte Änderungen ausdrücklich verwerfen. |

Bei paginierten Ergebnissen `nextOffset` als `offset` übergeben, bis der Wert null ist. `limit` liegt zwischen 1 und 200. Innerhalb einer MCP-Sitzung bevorzugt die Zeichenkette `stableId` als `node` verwenden. Sie bleibt beim Umbenennen erhalten und gilt nur für das geöffnete Dokument. Bei doppelten numerischen IDs ist sie erforderlich.

In `run_python` ist `ge` bereits geladen. Python verwendet interne Knotennummern. Die `stableId` aus `find_nodes` mit `ge.resolveId(stableId)` in eine Python-Knotennummer übersetzen. Die XML-Nummer `nodeId` kann einen anderen Knoten bezeichnen. Python-Variablen bleiben pro Dokument erhalten. Eine Ausnahme oder Zeitüberschreitung nimmt die undo-fähigen Szenenänderungen dieses Aufrufs zurück. Python-Variablen und die Auswahl gehören nicht zum Undo-Verlauf.

Ein Stapel entspricht einem Undo-Schritt. Scheitert ein Eintrag, rollt der Server den ganzen Stapel zurück. Für den Materialwechsel eines Shapes dient etwa `{"node":42,"material":{"slot":0,"materialId":5}}`. Die Zählung beginnt bei 0, das Material muss existieren.

## KI-Kamera und PNG-Ausgabe

Mit `--render` stehen die Kamerawerkzeuge auch bei reinem Lesezugriff zur Verfügung. `--write --python` schließt sie bereits ein. Der erste Kameraaufruf lädt die GPU-Daten. Bei großen Maps kann das länger als eine Minute dauern. Für solche Projekte beim MCP-Client ein ausreichend langes Zeitlimit wählen, beispielsweise 180 Sekunden.

```powershell
& $ge --headless --mcp --root "D:\Mods" --render
```

Jedes geöffnete Dokument hat eine eigene Kamera. Sie verwendet bei Maps die gespeicherte Perspektive als Startwert, falls vorhanden. Bei Modellen wählt sie einen Ausschnitt um das Objekt. Kamerabewegungen ändern weder die I3D noch den Undo-Verlauf. Der Server hält die zuletzt verwendete Szene auf der GPU. Positionsänderungen und weitere Perspektiven derselben Szene verwenden die geladenen Ressourcen weiter.

| Werkzeug | Beispiel nach `open_document` | Ergebnis |
|---|---|---|
| `get_camera` | `{"document":1}` | Position, Winkel, Sichtfeld, orthografische Höhe und Bildgröße |
| `set_camera` | `{"document":1,"camera":[10,6,20,0,0],"lookAt":[0,3,0],"fov":50}` | Kamera platzieren und auf einen Weltpunkt ausrichten |
| `screenshot` | `{"document":1,"node":42,"ids":true,"size":[1280,720]}` | Knoten einrahmen, PNG und Metadaten einschließlich nummerierter Objekte zurückgeben |
| `visible_objects` | `{"document":1,"category":"bridge","grouped":false}` | Sichtbare Knoten mit Pixelanzahl, Begrenzungsrahmen, Beispielpixel und stabiler ID |
| `pick_pixel` | `{"document":1,"pixel":[640,360]}` | Gerenderte Oberfläche am Pixel ab der linken oberen Bildecke, Weltposition, Knoten und Gruppe, bei Hintergrund `hit: null` |

`screenshot` zeigt auch ungespeicherte Änderungen. Alle Kameraoptionen von `set_camera` funktionieren direkt in `screenshot` und bleiben pro Dokument erhalten. Für einen Vorher-Nachher-Vergleich beim zweiten Bild nur `document` angeben. Mit `reset: true` wird wieder die Ausgangsperspektive gewählt.

- `camera` enthält X, Y, Z in Metern, danach Yaw und Pitch in Grad. Y zeigt nach oben, der Blick bei 0° entlang −Z. `lookAt` ersetzt die Richtung. Der vertikale Bildwinkel `fov` liegt zwischen 5° und 150°.
- `node` akzeptiert eine eindeutige XML-Nummer oder die `stableId` aus `find_nodes`, `pick_pixel` oder den Bildmarkierungen. Beim Einrahmen bleibt die Blickrichtung erhalten.
- `overview: true` zeigt das gesamte Terrain senkrecht von oben. Für einen Ausschnitt `camera` mit Pitch −90° und `orthoHeight` in Metern angeben. Eine neue `camera` ohne `orthoHeight` schaltet zurück zur Perspektive.
- `size` ist Breite und Höhe in Pixeln, standardmäßig 1280 × 720. Jede Seite darf bei MCP 128 bis 1568 und bei der CLI 128 bis 4096 Pixel lang sein.
- `ids: true` setzt nummerierte Markierungen auf tatsächlich bedeckte Pixel. Die Liste `labels` ordnet die Nummern den Knoten zu. `labelLimit` begrenzt nur diese Anzeige (Standard 16, maximal 200). Bei sich überlappenden Nummern fallen einzelne Markierungen weg.
- `time` setzt die Zeit für Render-Effekte in Sekunden (0 bis 86400). `render` in der Antwort enthält GPU, Dreiecke und Zähler für geladene und fehlende Ressourcen. Die Texturgröße ist bei Terrain auf 512, sonst auf 2048 Pixel begrenzt.

### Sichtbare Objekte finden und prüfen

Die GPU erzeugt bei Bedarf einen Objekt-ID-Puffer in der Auflösung der KI-Kamera. Derselbe Blick, dieselbe Renderzeit und derselbe Dokumentstand verwenden dieselben Pixeldaten. Die Zuordnung gilt für die aktuelle Perspektive. Dauerhaft innerhalb einer Sitzung den Wert `object.stableId` verwenden. Die Nummern im Bild können sich schon nach einer Kamerabewegung ändern.

1. Mit `visible_objects` und `{"document":1,"category":"bridge"}` alle Brücken im Bild suchen. Für eine vollständige Liste aller Kategorien den Filter weglassen. `name` sucht nach einem Namensteil. Die Antwort enthält `total` und bis zu 200 Einträge pro Seite. Für weitere Seiten `nextOffset` als `offset` übergeben.
2. `bounds` ist der kleinste Rahmen in Pixeln als `[links,oben,rechts,unten]` einschließlich der Randpixel. Der zurückgegebene `pixel` liegt auf der sichtbaren Fläche. Mit `pick_pixel` dort die Weltposition und das konkrete Bauteil abfragen. `grouped` fasst standardmäßig Bauteile der nächsten gesperrten I3D-Gruppe (`lockedgroup`) zusammen. Mit `false` bleibt jeder Knoten einzeln sichtbar.
3. Mit `screenshot` und `{"document":1,"category":"bridge"}` nur die sichtbaren Flächen der Brücken türkis markieren. Für ein einzelnes Objekt oder einen Teilbaum `highlight` mit dessen ID verwenden. Bis zu sechs Ziele lassen sich gleichzeitig farblich unterscheiden, etwa mit `{"document":1,"highlight":[42,57]}`. In `highlights` stehen die RGB-Farbe und die sichtbare Pixelanzahl je Ziel in der angegebenen Reihenfolge. Eine Pixelanzahl von null bedeutet, dass in diesem Bild kein Pixel des Ziels markiert wurde. `matchedObjects` zählt die Treffer unabhängig von den Nummern. Für eine automatisch eingerahmte Nahansicht mit Markierung `detail` mit derselben ID angeben. Die Kamera übernimmt diese Perspektive.

Die Kategorien `bridge`, `road`, `building`, `vegetation`, `water`, `rock`, `fence`, `gate` und `other` werden aus Namen, Elternknoten und Referenzpfaden geschätzt. Ungewöhnliche Namen können zu Fehlzuordnungen führen. Die ungefilterte Liste benötigt keine Klassifikation.

Pro Pixel gibt es einen Treffer. Bei Kantenglättung entscheidet die größte Abdeckung der Objekte, bei Gleichstand die vordere Fläche. Vollständig verdeckte Knoten fehlen. Alpha-Tests wie bei Blättern gelten auch für die Auswahl. Bei überblendeten Materialien zählen Fragmente ab 10 % Deckkraft. Die Tiefenangabe für durchsichtige Flächen ist angenähert. Gelände und per Dichtekarte erzeugte Pflanzen erkennt `pick_pixel` als `terrain` bzw. `foliage`. Diese Flächen haben keine getrennten Objekt-IDs pro Grashalm. Die Objektliste enthält die sichtbaren Szenenknoten einschließlich der Referenzinstanzen.

### PNG per CLI

Die CLI schreibt jeweils eine neue PNG-Datei. Sie nimmt dieselben Kameraoptionen entgegen. Bei mehreren Szenen im Mod mit `--scene` auswählen.

```powershell
& $ge --headless render "D:\Mods\FS25_Hof.zip" --scene hof.i3d --node 42 --ids --size 1600x900 --output hof.png | ConvertFrom-Json
& $ge --headless render "D:\Maps\map.i3d" --overview --size 2048x2048 --output karte.png | ConvertFrom-Json
& $ge --headless render "D:\Maps\map.i3d" --camera "10,6,20,0,0" --look-at "0,3,0" --fov 50 --time 2 --output einfahrt.png | ConvertFrom-Json
& $ge --headless render "D:\Maps\map.i3d" --camera "10,400,20,0,-90" --ortho-height 120 --output ausschnitt.png | ConvertFrom-Json
& $ge --headless render "D:\Maps\map.i3d" --category bridge --ids --label-limit 4 --ungrouped --output bruecken.png | ConvertFrom-Json
& $ge --headless render "D:\Maps\map.i3d" --highlight "42,57" --output markiert.png | ConvertFrom-Json
& $ge --headless render "D:\Maps\map.i3d" --detail 42 --output detail.png | ConvertFrom-Json
```

### Bildvarianten

| CLI | MCP | Ergebnis |
|---|---|---|
| `--object-map` | `screenshot` mit `"mode":"objects"` | Farbflächen für alle im Bild sichtbaren Knoten, ohne Nummernlimit. Zur eindeutigen Identifikation `pick_pixel` verwenden. |
| `--semantic-map` | `"mode":"semantic"` | Farben nach Kategorie mit RGB-Legende, Feldpolygonen auf dem Gelände und Bewuchs. |
| `--depth --depth-range 500` | `"mode":"depth","depthRange":500` | Lineare Kameratiefe in Graustufen. Nah ist hell, fern dunkel, der Hintergrund schwarz. Ohne Reichweite gilt die größte sichtbare Tiefe. |
| `--node 42 --auto-view` | `"node":42,"autoView":true` | Wählt unter acht Probeansichten die mit den meisten sichtbaren Zielpixeln. |
| `--node 42 --views 4` | `render_views` mit `"node":42,"views":4` | Ein bis acht Ansichten um das Ziel. Bei mehreren Bildern entstehen Dateien wie `zweite-01.png`, `zweite-02.png` usw. |
| `--baseline` oder `--compare` | `"baseline":true` oder `"compare":true` | Vergleich in einer laufenden Sitzung. |

## Dateien und Grenzen

- Einzelne I3Ds als neue I3D im selben Ordner exportieren. Für bearbeitete Shapes, Animationen und Terrain-Raster entstehen neue Begleitdateien. Unveränderte Ressourcen bleiben gemeinsam referenziert. Für Änderungen an weiteren XML-Dateien wie `modDesc.xml` den Mod-Ordner oder das ZIP öffnen.
- Mod-Ordner und ZIPs ergeben ein neues ZIP mit der bearbeiteten I3D. Bei Ordnern greift die Dateiauswahl des Mod-Packers, u. a. ohne versteckte Dateien mit führendem Punkt. Für die CLI das ZIP neben den Eingabemod legen. Bestehende Ziele werden abgewiesen.
- Jedes geöffnete Dokument bearbeitet eine Szene separat. Beim Export werden weitere Dateien aus der Quelle gelesen. Für eine zweite Szene desselben Mods das gerade exportierte ZIP erneut öffnen und ein weiteres Ausgabeziel wählen.
- `modified` beschreibt Abweichungen vom Original, `unexported` Änderungen seit dem letzten Export. `save_as` wechselt die Quelle nicht.
- Ohne Python und Rendering wird nur Szenen-XML geladen. Bei aktivierter Kamera oder Python lädt der Server zusätzlich referenzierte Shapes und verfügbare Geländehöhen. Für ZIPs legt er pro Dokument eine temporäre Kopie an, die beim Schließen entfernt wird. Die Grenzen liegen bei 16 GiB entpackter Größe und 256 MiB pro geladenem Szenen-XML.
- `validate` bleibt eine XML-Prüfung. Für weitere Prüfungen und Werkzeuge wie Splines, Terrain, Materialien, Animationen und Mod-Daten siehe `api_reference`. Die gemeinsame Referenz enthält auch Desktop-Funktionen. Fenster, Zwischenablage, Renderaufträge und direkte Dateiausgaben sind innerhalb von Python gesperrt. Bilder über das MCP-Werkzeug `screenshot` anfordern. Beim Modellimport `textures=False` verwenden. Lua wird nicht ausgeführt.
- Nur vertrauenswürdige Skripte und Clients zulassen. Der Skriptschutz für MCP ist aktiv, direkte Python-Schreibzugriffe sind gesperrt. Die Ausführung erfolgt im selben Prozess. Der Schutz bietet keine vollständige Isolation gegen bösartigen Code.

## Prüfung nach dem Build

```powershell
cargo build --release -p app
python scripts/test_headless.py dist/betterGE.exe
python scripts/test_headless_python.py dist/betterGE.exe
python scripts/test_headless_render.py dist/betterGE.exe
python scripts/test_headless_session.py dist/betterGE.exe
python scripts/test_headless_convert.py dist/betterGE.exe samples/modhub/FS22_limeStation.zip
cargo test --release -p app mcp
cargo test --release -p app fs22
```
