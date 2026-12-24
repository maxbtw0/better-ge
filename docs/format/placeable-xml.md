# Placeable-XML (Gebäude-XML)

Quelle: Basegame FS25 `data/placeables/**` (488 Placeable-XMLs) und `shared/xml/schema/placeable.xsd`,
`animatedObjects.xsd`. Code: `crates/scene/src/placeable/`.

## Lesen/Schreiben

- **verifiziert (Roundtrip)**: Alle 488 Basegame-Placeable-XMLs werden mit `i3dxml` byte-identisch gelesen und
  geschrieben (`cargo test -p scene basegame_placeables_parse -- --ignored`). Darin sind 327 Animated Objects,
  1285 Keyframes, 2469 Areas und 112 Füllebenen.
- Neue Elemente übernehmen die Einrückung der Datei (meist vier Leerzeichen), neue Abschnitte kommen vor `<i3dMappings>`.

## i3dMappings

- `node="0>5|1|1"`: Index der obersten Ebene unter `<Scene>`, dann `>` und die Kindindizes durch `|` getrennt;
  oberste Ebene allein `"0>"`. Gleiches Format wie die GE-Indexpfade (`MapDocument::index_path`).
- Verweise in der XML (`node`, `startNode`, `triggerNode`, `linkNode`, …) sind Mapping-IDs. **Hypothese**: Ohne
  passende ID wird der Wert als Indexpfad gelesen.

## Animated Objects

```xml
<animatedObject saveId="door01">
    <animation duration="1.5">                       <!-- Sekunden, Standard 3 -->
        <part node="door01">
            <keyFrame time="0.2" rotation="0 0 0"/>  <!-- time: Anteil an duration -->
            <keyFrame time="1.0" rotation="0 150 0"/>
        </part>
        <clip rootNode="…" name="…" filename="….i3d"/> <!-- i3d-Animation, siehe i3d-anim.md; ohne filename aus der i3d des Gebäudes -->
    </animation>
    <controls triggerNode="triggerDoor01" posAction="ACTIVATE_HANDTOOL" posText="action_openDoor" negText="action_closeDoor"/>
    <sounds>
        <moving linkNode="door01" template="woodDoorSqueaksSmall"/>
        <posEnd linkNode="door01" template="woodDoorOpen"/>
        <negEnd linkNode="door01" template="woodDoorCloseRandom"/>
    </sounds>
</animatedObject>
```

- Keyframe-Werte sind **absolute lokale** Werte (rotation in Grad). Fehlt ein Kanal, gilt laut XSD der i3d-Wert
  („values read from i3d node“). Im Basegame tragen Keyframes meist nur den animierten Kanal.
- Keyframe-Zeiten sind **relative Einheiten**: Die Animation wird auf den größten Keyframe des Objekts
  skaliert. Mod Bavarian Cowshed (FS25, funktioniert im Spiel) nutzt 0–3 bei Door05/06 (Griff 0–1, Tür 1–2,
  zweiter Griff 2–3), pigBarn 0–1.2, das Basegame meist 0–1. Die frühere Annahme „Begrenzung bei 1“ war falsch.
- **Hypothese**: linear zwischen Keyframes (Euler komponentenweise), vor dem ersten bzw. nach dem letzten
  Keyframe gilt dessen Wert, Sichtbarkeit springt.
- Basegame-Standards: `posAction="ACTIVATE_HANDTOOL"` (alle), Texte `action_openDoor/closeDoor` (329×) oder
  `action_openGate/closeGate` (118×). Sound-Ereignisse `moving`, `posEnd`, `negEnd`.

## Areas

| Abschnitt | Element | Punkte |
|---|---|---|
| `clearAreas` | `clearArea` | start/width/height |
| `leveling/levelAreas` | `levelArea` (+ `groundType`) | start/width/height |
| `leveling/paintAreas` | `paintArea` (+ `groundType`) | start/width/height |
| `indoorAreas` | `indoorArea` | start/width/height |
| `placement/testAreas` | `testArea` | start/end |
| `tipOcclusionUpdateAreas` | `tipOcclusionUpdateArea` | start/end |
| `ai/updateAreas` | `updateArea` | start/end |

- Im Basegame sind Width/Height bzw. End Kinder des Start-TGs. Drei Punkte ergeben ein Parallelogramm
  (Start → Width, Start → Height). **Hypothese**: Start/End ist ein Quader im lokalen Raum des Starts.
- `leveling` neu: `requireLeveling="true" maxSmoothDistance="3" maxSlope="75" maxEdgeAngle="30"` (Basegame-Werte).

## Füllebenen

- `fillPlane` (Silos, Güllebehälter), `foodPlane`, `strawPlane`, `waterPlane` (Ställe) mit `minY`/`maxY`,
  optional `changeVisibility`. **Hypothese**: lokale Y-Translation = minY + (maxY − minY) · Füllgrad.
- `simpleFillplane` (Verkaufsstellen, nur `node` + `fillTypes`): **Hypothese**: nur ein-/ausgeblendet.
- `dynamicFillPlane`, `dynamicFoodPlane`, `fillVolume`: Haufen, nicht nachgebildet.

## Trigger

- Verweise auf Trigger stehen in `triggerNode` (controls, loadTrigger, unloadTrigger, palletTrigger, baleTrigger,
  woodTrigger, infoTrigger, lights/group, wardrobe, sleeping, …), `exactFillRootNode` (Ablade-Fläche),
  `playerTrigger`, `playerTriggerNode`, `playerActionTrigger`, `activationTriggerNode`, `sellTriggerNode`
  sowie `animals/loadingTrigger node`.
- Die Trigger-Shapes in der i3d tragen `trigger="true"` (meist `nonRenderable="true"`).
- FS25: `<triggerMarkers><triggerMarker node="markerMilk" filename="$data/shared/assets/marker/markerIconMilk.i3d"/>`
  setzt das schwebende Symbol über einem Trigger.
