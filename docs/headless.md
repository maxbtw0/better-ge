# Better GE ohne Editorfenster

Die Release-EXE öffnet mit `--headless` keine Oberfläche und initialisiert weder GPU noch Python-Interpreter. Es gelten dieselben Laufzeitabhängigkeiten wie für die Editor-EXE. Der bisherige Aufruf `--mcp` allein verbindet sich weiterhin mit dem geöffneten Editor.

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

## Eigenständiger MCP-Server

Der MCP-Client startet einen Prozess pro Sitzung und spricht JSON-RPC über stdin/stdout. Er braucht weder eine laufende Editorinstanz noch eine Freischaltung in den Editor-Einstellungen. Der Prozess öffnet keinen Netzwerkport. Beispiel für einen Client mit `mcpServers` in JSON, Pfade anpassen.

```json
{
  "mcpServers": {
    "better-ge-headless": {
      "command": "D:/BetterGE/betterGE.exe",
      "args": ["--headless", "--mcp", "--root", "D:/Mods", "--write"]
    }
  }
}
```

`--root` ist Pflicht. Wähle den kleinstmöglichen Arbeitsordner. Pfade sind relativ zu diesem Ordner oder absolut innerhalb des Ordners. Ohne `--write` stehen die vier Werkzeuge zur Bearbeitung und Ausgabe nicht zur Verfügung. Beim Beenden gehen alle nicht exportierten Bearbeitungen verloren.

| Werkzeug | Beispiel für Argumente | Zweck |
|---|---|---|
| `list_projects` | `{}` | Unterordner, Mods, ZIPs und I3Ds finden. Mit `path` in einen Ordner wechseln. |
| `inspect_project` | `{"path":"FS25_Hof.zip"}` | Szenen und Mod-Metadaten lesen |
| `open_document` | `{"path":"FS25_Hof.zip","scene":"hof.i3d"}` | Dokument öffnen, zurückgegebene Nummer als `document` verwenden |
| `list_documents` | `{}` | Arbeitsordner, Schreibmodus und offene Dokumente anzeigen |
| `get_scene_summary` | `{"document":1}` | Knotentypen, Ressourcenanzahl und Änderungsstand |
| `find_nodes` | `{"document":1,"name":"Tor","tag":"TransformGroup"}` | Namensteile, Tag oder direkte Kinder von `parent` suchen |
| `get_node` | `{"document":1,"node":42}` | Attribute, lokale Transformation und Weltposition |
| `list_resources` | `{"document":1,"kind":"materials"}` | Materialien oder Dateien (`files`) suchen |
| `validate` | `{"document":1}` | Doppelte Knoten-IDs und ungültige Verweise auf Material- oder Datei-IDs an Szenenknoten finden |
| `edit_nodes` | `{"document":1,"edits":[{"node":42,"scale":[1,1,1]}],"dryRun":true}` | Änderungen gemeinsam anwenden oder probeweise ausführen |
| `undo`, `redo` | `{"document":1}` | Einen kompletten Stapel zurücknehmen oder wiederholen |
| `save_as` | `{"document":1,"output":"FS25_Hof_neu.zip"}` | Neue Datei exportieren |
| `close_document` | `{"document":1}` | Schließen. Mit `discard:true` unexportierte Änderungen ausdrücklich verwerfen. |

Bei paginierten Ergebnissen `nextOffset` als `offset` übergeben, bis der Wert null ist. `limit` liegt zwischen 1 und 200. Innerhalb einer MCP-Sitzung bevorzugt die Zeichenkette `stableId` als `node` verwenden. Sie bleibt beim Umbenennen erhalten und gilt nur für das geöffnete Dokument. Bei doppelten numerischen IDs ist sie erforderlich.

Ein Stapel entspricht einem Undo-Schritt. Scheitert ein Eintrag, rollt der Server den ganzen Stapel zurück. Für den Materialwechsel eines Shapes dient etwa `{"node":42,"material":{"slot":0,"materialId":5}}`. Die Zählung beginnt bei 0, das Material muss existieren.

## Dateien und Grenzen

- Einzelne I3Ds als neue I3D im selben Ordner exportieren. Relative Verweise einschließlich Shapes und Animationen bleiben bestehen. Die neue Szene nutzt dieselben externen Dateien. Vor weiteren Geometrieänderungen am besten eine vollständige Mod-Kopie anlegen.
- Mod-Ordner und ZIPs ergeben ein neues ZIP mit der bearbeiteten I3D. Bei Ordnern greift die Dateiauswahl des Mod-Packers, u. a. ohne versteckte Dateien mit führendem Punkt. Für die CLI das ZIP neben den Eingabemod legen. Bestehende Ziele werden abgewiesen.
- Jedes geöffnete Dokument bearbeitet eine Szene separat. Beim Export werden weitere Dateien aus der Quelle gelesen. Für eine zweite Szene desselben Mods das gerade exportierte ZIP erneut öffnen und ein weiteres Ausgabeziel wählen.
- `modified` beschreibt Abweichungen vom Original, `unexported` Änderungen seit dem letzten Export. `save_as` wechselt die Quelle nicht.
- Diese Version bearbeitet das Szenen-XML. Sie entpackt keine ZIPs und lädt weder Shapes noch externe Texturen. XML-Dateien sind auf je 256 MiB begrenzt. Die Prüfung umfasst keine Geometrie, externen Dateien oder Spiellogik. Rendering, freie Python-Aufrufe, Lua und Terrain-Pinsel sind im Headless-Modus nicht verfügbar.

## Prüfung nach dem Build

```powershell
cargo build --release -p app
python scripts/test_headless.py target/release/betterGE.exe
cargo test --release -p app mcp::stdio
```
