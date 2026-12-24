# `.i3d.anim` – Animationen

Status: **[V]** verifiziert, **[H]** Hypothese. Grundlage: alle 19 Dateien des Basegames (Version 7, 9, 10) und 18 aus Mods
und Mapsicherungen des Nutzers (Version 7, 10), zusammen byte-identisch gelesen und geschrieben, ohne Restbytes.
Python: `research/anim/anim.py`, Prüfung `cd research && py -3.12 anim_check.py [Ordner]`. Rust: `crates/anim`, Anbindung
an die Szene in `crates/scene/src/animation.rs`.

Verweis in der i3d nach `</Scene>`: `<Animation externalAnimFile="x.i3d.anim"/>`.

## Aufbau [V]
Little Endian, unverschlüsselt.

| Element | Inhalt |
|---|---|
| Datei | `u32` Version, `u32` Anzahl, Sets |
| Set | Name, `u32` Anzahl, Clips |
| Clip | Name, `f32` Dauer, `u32` Anzahl, Spuren |
| Spur | `u32` nodeId, `u32` Anzahl, Keys |
| Key | `f32` Zeit, `u32` Maske, dann je gesetztem Bit 0, 1, 2 drei `f32` |
| Name | `u32` Länge in Bytes, Bytes, mit Nullen auf 4 Byte aufgefüllt |

Versionen 7, 9 und 10 sind gleich aufgebaut. Version 8 kam nicht vor, wird als gleich angenommen **[H]**. Andere lehnt der Leser ab.

### Maske

| Bit | Bedeutung | Status |
|---|---|---|
| 0, 1, 2 | Translation, Rotation, Skalierung vorhanden | [V] |
| 3 | Sichtbarkeit; die XML-Form hat dieses Attribut, in den Dateien kam das Bit nie vor. Der Leser lehnt es ab | [H] |
| 4, 5, 6 | linear in den Key hinein, für Translation, Rotation, Skalierung (`iptin`, `iprin`) | [H] |
| 7, 8, 9 | linear aus dem Key heraus (`iptout`, `iprout`) | [H] |

Beobachtete Werte: Basegame nur `0x1`, `0x2`, `0x3`, `0x4`; Mods auch `0x91`, `0x122`, `0x1b3`, `0x3f7`. Die Bits 4–9
waren immer genau für die vorhandenen Kanäle gesetzt, daher die Deutung. Für die Skalierung kennt das XML-Schema kein
Gegenstück. Better GE erhält die Bits, wertet sie aber nicht aus.

## Regeln
- Zeiten je Spur streng steigend, alle Keys einer Spur mit denselben Kanälen **[V]** (alle Dateien; der GE meldet sonst Fehler).
- Je Clip höchstens eine Spur pro Node **[V]** (Basegame).
- Fehlt ein Node in der i3d, überspringt der GE laut Meldungstext das ganze Set („Animation set … skipped“) **[H]**.
- Das Set gehört im Spiel zu einem Node (`getAnimCharacterSet(node)`); in den Placeable-XMLs steht dort (`rootNode`) der
  Node der ersten Spur **[H]**.
- **`<clip filename>` einer Placeable-XML** überträgt die Animation einer anderen i3d auf `rootNode`. Better GE geht vom Node
  der ersten Spur aus und folgt der Lage im Baum (Kind-Positionen), nicht Namen oder `nodeId`s. So finden alle Placeable-Clips
  des Basegames ihre Nodes, die Ruhelagen passen auf 2 cm (`research/anim_clips.py`). Dass die Engine so zuordnet: **[H]**.

## Bedeutung
- **Zeit und Dauer in Millisekunden [V]:** Key-Abstände sind Vielfache von 33,3 ms (30 Bilder/s); Fahrzeug-XMLs geben
  dieselben Zahlen als `clipEndTime` an (`lt408L`: 4250).
- **nodeId = `nodeId` der i3d [V]:** alle Spuren des Basegames haben einen Node, und dessen Ruhelage kommt als Key vor.
- **Lokale Werte, Reihenfolge T, R, S; Rotation als Euler in Radiant, wie in der i3d nur nicht in Grad [V]:** Bei allen sieben
  Placeables entspricht der Clip am Anfang oder Ende der Ruhelage der i3d (Matrizen auf 1e-4). Bei den Fahrzeugen trifft ein
  Key die Ruhelage in allen Dateien außer einer Spur in `v452R` und einigen in `favorit254` (Ruhelage dort außerhalb der Bewegung).
- **Abgespielt wird 0 bis Dauer.** Keys dürfen davor und danach liegen (bis −633 s bei 3,3 s Dauer) **[V]**: Clips einer
  Zeitleiste enthalten oft dieselben Keys, nur um den Clip-Anfang verschoben. Zwischen einem Key vor 0 und einem nach der
  Dauer muss also interpoliert werden, statt nur Keys im Fenster zu betrachten.
- **Schleifen** stehen nicht in der Datei **[V]**; das Spiel schaltet sie je Track (`setAnimTrackLoopState`).

### Interpolation [H]
Better GE rechnet Translation und Skalierung linear und dreht auf dem kürzesten Weg (Quaternion, Slerp). Außerhalb der Keys
gilt der erste bzw. letzte Key.

- *Für Quaternion:* Mods haben zwischen Keys mit 16 bis 42 ms Abstand Euler-Sprünge wie −179,9° → 179,8° (`idleSource`,
  `s_w_walkSource`). Komponentenweise wäre das je ein Bild lang eine volle Umdrehung. Im Basegame sind Umdrehungen in Schritte
  unter 180° geteilt (Haspel `fd250` 72°, `g4010Q` 90°). Einzige Ausnahme: `v452R`, `closeDoorSource`, Node 301, −330° → 0°.
- *Offen:* Ob Keys **ohne** Linear-Bits geglättet werden (Spline), wie es die Attribute nahelegen. Das betrifft fast alle
  Basegame-Dateien. Bei deren dichten Keys ist der Unterschied klein (Tore: höchstens 0,03 rad zu Catmull-Rom), bei groben
  Keys sichtbar. Klären lässt es sich nur im GE oder Spiel mit wenigen, weit entfernten Keys.

## XML-Form
Statt der Datei kann die Animation in der i3d stehen (Schema i3d 1.6). Kein Beispiel gefunden; Better GE liest sie nicht,
behält sie beim Speichern aber.

```xml
<Animation>
  <AnimationSets>
    <AnimationSet name="…">
      <Clip name="…" duration="…">
        <Keyframes nodeId="…">
          <Keyframe time="…" translation="x y z" rotation="x y z" scale="x y z" visibility="true"
                    iptin="linear" iptout="linear" iprin="linear" iprout="linear"/>
```

## Speichern in Better GE
Ein relativ verwiesenes `.anim` wird in einen neuen Ordner mitkopiert. Eine umbenannte Szene bekommt eine eigene Kopie
`<name>.i3d.anim`, der Verweis wird angepasst. `$data`-Verweise bleiben. Better GE vergibt vorhandenen Nodes beim Speichern
keine neuen `nodeId`s, die Zuordnung bleibt gültig. Der GE nummeriert dagegen neu und schreibt die `.anim` selbst **[H]**.
Geänderte Animationen schreibt Better GE zusammen mit der i3d. Kommt das Original aus dem Basegame, entsteht eine eigene Datei
neben der i3d. Beim Einfügen einer i3d als eigene Objekte und beim Speichern einer Auswahl als Asset ziehen die Spuren der
kopierten Nodes mit (`nodeId`s umgeschrieben, Werte an den neuen Parent angepasst). Set-Namen bekommen dabei bei Bedarf eine Nummer.
