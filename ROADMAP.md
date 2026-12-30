# Roadmap

Das ist für Better GE geplant. Die Reihenfolge kann sich ändern, feste Termine gibt es nicht.
Was heute schon geht und wo es noch hakt, steht in der [README](README.md).

## Als Nächstes

- **Erstes Release** mit Installer, der alles Nötige mitbringt
- **Konverter FS22 → FS25:** mehr Mods im Spiel testen, weniger Nacharbeit bei Shop-Einträgen, Animationen und Materialien, ganze Maps zuverlässiger übernehmen
- **Spieltests:** Straßenverkehr aus dem Road Toolkit, animierte Tore, gesetzte Gebäude und neue Mods aus Spielinhalt

## Geplant

### Fahrzeuge und Gebäude
- Schmutz, Kratzer, Schnee, Nässe und Lichter per Regler ansehen
- Füllstände im Fahrzeug simulieren
- Zwillingsräder in Config-Vorschau und Shop-Bild
- Sounds im Placeable Toolkit anhören

### Maps
- Übersichtskarte direkt aus der Map rendern
- Kollisionskarten und Schneemaske für Innenräume erzeugen
- Verkehrssystem anlegen und parkende Autos ein- und ausblenden
- Brücken und Tunnel im Road Toolkit
- Gebäude bearbeiten, die nur in der `placeables.xml` stehen

### Darstellung
- Füllgut-Haufen, Partikel und Nachbearbeitungseffekte
- Wind, Jahreszeiten und Pflanzreihen in der Vegetation
- Wassersimulation mit Schaum, Volumenwolken und Bodennebel
- Weitere Shader mit dem GIANTS Editor abgleichen

### Import, Blender und Python
- Skinning und Animationen beim Import von glTF und FBX
- Modifier und Shape Keys über die Blender-Bridge anwenden
- Billboards für Bäume und Pflanzen erzeugen
- Spielnamen und DLC-Inhalte im Asset Browser
- Dateiauswahl in Skriptfenstern

## Ideen

Noch nicht entschieden:

- Straßen aus OpenStreetMap übernehmen
- Bahnstrecken und Splines für KI-Helfer
- Heightmap-Stempel und automatische Bodentexturen
- Früchte und `sound.xml` einer Map verwalten

## Nicht geplant

- **Lua-Skripte des GIANTS Editors ausführen.** Better GE setzt auf Python.
