# `placeables.xml` und gesetzte Gebäude auf der Map

Stand FS25, geprüft an `mapUS`, `mapEU`, `mapAS` und den Schemas in `shared/xml/schema/`. Code: `crates/scene/src/map_placeables/`.
Die XML eines einzelnen Gebäudes steht in `placeable-xml.md`.

## Datei
- UTF-8 mit BOM, `<placeables version="…">`, vier Leerzeichen je Ebene, Kommentare zwischen den Einträgen. `version`: mapUS 2,
  mapAS 1, mapEU ohne. Schema: `savegame_placeables.xsd`, also dasselbe Format wie im Spielstand. **verifiziert**
- Laden und Schreiben der drei Basegame-Dateien ist byte-identisch. **verifiziert** (Test `basegame_files_round_trip`)
- Das Spiel findet die Datei über `modDesc.xml`: `<maps><map defaultPlaceablesXMLFilename="…">`. **verifiziert** im Schema
  (`modDesc.xsd`), im Spiel nicht getestet. Die Map-XML nennt die Datei nicht.

## Zwei Arten von Einträgen
| | in der i3d | Eintrag |
|---|---|---|
| vorplatziert | Node mit `onCreate = Placeable.onCreate` | `isPreplaced="true"` und dieselbe `uniqueId` |
| nur in der XML | nichts | `filename`, `position`, `rotation` (Grad), `uniqueId` optional |

- mapUS: 162 Einträge, davon 149 vorplatziert. Sie passen 1:1 zu den 149 Nodes. Von den 13 übrigen haben nur 2 eine `uniqueId`.
  **verifiziert**
- Weitere Attribute (Schema): `boughtWithFarmlandOverwrite`, `canBeDeletedOverwrite`, `defaultFarmProperty`, `farmId`, `tourId`,
  `name`, `nameL10nKey`, `price`, `age` … Kinder überschreiben den Startzustand der Bauteile (`customImage`, `farmhouse`,
  `wardrobe`, `productionPoint`, `animatedObjects` …). **verifiziert**
- `filename` kommt im Basegame als `$data/…` und als `data/…` vor. **verifiziert**
- Fehlt einem Gebäude der Eintrag oder die `uniqueId`, legt das Spiel es nicht richtig an. **Hypothese**

## Node in der i3d
```
preplaced_<name>      Benutzerattribute, trägt die Position
  placeable           ReferenceNode auf die i3d des Gebäudes (oder ihr Inhalt)
  props               eigene Deko zum Gebäude
  aiSplines           Splines für Helfer
```
- 146 der 149 Nodes haben genau diese drei Gruppen, 2 nur `placeable`, 1 eine weitere. **verifiziert**
- Attribute: `onCreate` (`scriptCallback`), `uniqueId`, `xmlFilename` (`string`) an allen 149, `aiSplines` (`string`, Indexpfad ab
  dem Node, meist `2`) an 145. **verifiziert**
- `uniqueId`: `preplaced_<name>_<32 Hexziffern>`. **verifiziert** als Schreibweise, dass das Spiel nur Eindeutigkeit verlangt, ist
  **Hypothese**.
- `xmlFilename` in Mods relativ zum Mod-Ordner: **Hypothese** (im Basegame steht immer `$data/…`).
- Kein Gebäude liegt in einem anderen. **verifiziert**

## Baugrenze
```xml
<map>
    <placeableSystem>
        <boundary>
            <point translation="x z"/>
```
- Steht in der Map-XML, nicht in der `placeables.xml` (Schema `mission00.xsd`). **verifiziert**
- Keine Basegame-Map gibt eine vor. Wiederholter erster Punkt am Ende, mindestens drei Punkte und der Standard ohne Angabe
  (Quadrat 40 m vom Rand) sind **Hypothese**.
