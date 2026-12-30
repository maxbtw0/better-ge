# Better GE über MCP erkunden

Diese Anleitung gilt für den laufenden Editor. Für den eigenständigen Server mit `--headless --mcp` siehe [Headless-Modus](headless.md).

## Ein Objekt wiederfinden

`status` liefert für die Auswahl jeweils `node`, `name`, `path` und `stableId`. Die Kennung gilt für die
Lebensdauer des geöffneten Dokuments. Sie bleibt beim Umbenennen, Verschieben und Umhängen erhalten.
Duplikate haben eigene Kennungen. Nach dem Löschen oder dem erneuten Öffnen liefert `resolveId` für die
alte Kennung `None`. Der Editor schreibt die Kennungen nicht in die I3D-Datei.

```python
key = ge.getStableId(ge.getSelected()[0])
# In einem späteren run_python-Aufruf
node = ge.resolveId(key)
if node is not None:
    print(ge.getName(node))
```

## Mit der KI-Kamera arbeiten

`screenshot` rendert 1280 × 720 Pixel in ein eigenes Ziel. Die erste Aufnahme übernimmt die Blickrichtung
des Nutzers. Alle MCP-Clients desselben Editors teilen sich danach die KI-Kamera. Mit `fromUser` übernimmt
sie erneut die aktuelle Editoransicht. Die Kamera im Editor bleibt unverändert.

| Argumente für `screenshot` | Ergebnis |
|---|---|
| `{"fromUser":true,"ids":true}` | Blick des Nutzers mit nummerierten Objekten |
| `{"camera":[450,150,-230,0,-90],"ids":true}` | Senkrechter Blick nach unten, Position in Metern, Gier- und Neigungswinkel in Grad |
| `{"node":42}` | Auf den Knoten und seine Kinder fokussieren. Alternativ `stableId` übergeben |
| `{"window":true}` | Tatsächliches Editorfenster. Nur einzeln verwenden |

Die gelben Zahlen entsprechen den numerischen Knoten. In der Antwort stehen zusätzlich Name,
`stableId` und Bildpunkt je Beschriftung. Die Kamera nutzt die geladenen Daten und die Darstellungseinstellungen
des Editors. Bei neuen Blickwinkeln können zunächst niedrig aufgelöste Texturen erscheinen.

## Räumliche Abfragen mit `spatial`

Alle Weltpositionen sind in Metern angegeben. Y zeigt nach oben. Bildkoordinaten beginnen links oben.

| Beispiel | Abfrage |
|---|---|
| `{"mode":"radius","center":[0,5,0],"radius":15}` | Meshes, deren Begrenzungsbox die Kugel berührt oder schneidet |
| `{"mode":"nearest","center":[0,5,0],"name":"tree"}` | Nächste Box mit passendem Namensbestandteil |
| `{"mode":"box","min":[0,0,0],"max":[10,20,30]}` | Meshes in der Weltbox |
| `{"mode":"overlap","node":42}` | Andere Boxen, die sich mit der Box des Teilbaums überschneiden |
| `{"mode":"raycast","origin":[0,100,0],"direction":[0,-1,0]}` | Erster Treffer auf einem auswählbaren Mesh oder dem Gelände |
| `{"mode":"ground","xz":[10,20]}` | Geländehöhe, Neigung in Grad, stärkste Textur und Bewuchs |
| `{"mode":"visible"}` | Stichprobe der sichtbaren Objekte mit Bildpunkten |
| `{"mode":"pixel","pixel":[640,360]}` | Strahl durch ein Pixel der aktuellen KI-Kamera |

Die ersten vier Abfragen verwenden achsenparallele Weltboxen. Überschneidungen sind Kandidaten für eine
genauere Prüfung. Der Abstand bezieht sich auf den nächsten Punkt der Box. Bei Gruppen fasst `overlap`
die Meshes der Kinder zusammen. `limit` begrenzt Listen auf 1 bis 500 Treffer, voreingestellt sind 50.

Die Bildbeschriftung und `visible` verwenden ein Raster mit 32 × 18 Strahlen. Bis zu 60 Beschriftungen
erscheinen im Bild. Kleine Objekte können durch das Raster fallen. Mit `pixel` lässt sich gezielt
nachprüfen. Die Strahlen nutzen die Auswahlgeometrie des Editors. Transparente Texturbereiche,
Bewuchs und rein visuelle Effekte können vom gerenderten Bild abweichen. Referenzen liefern den
zugehörigen ReferenceNode. Nach Änderungen an der Szene empfiehlt sich eine neue Aufnahme.
