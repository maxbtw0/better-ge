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
- `dynamicFillPlane`, `dynamicFoodPlane`, `fillVolume`: Haufen. `node` ist ein geschlossenes, unsichtbares
  Volumen-Mesh (`nonRenderable`) [verifiziert an den Basegame-Meshes]. Attribute: `defaultFillType`,
  `maxAllowedHeapAngle` (Grad), `maxDelta` (m), `capacity` (l), `allSidePlanes`, `maxSubDivEdgeLength`.
  **Hypothese** (Beispielhaufen im Placeable Toolkit): Die Oberfläche steigt vom Rand des Volumens mit
  `maxAllowedHeapAngle` an, höchstens um `maxDelta`; ohne Angabe 35° und 1 m. Stütze: `cowBarnMedium` ergibt damit
  8.997 l bei `capacity="10000"`.

## Trigger

- Verweise auf Trigger stehen in `triggerNode` (controls, loadTrigger, unloadTrigger, palletTrigger, baleTrigger,
  woodTrigger, infoTrigger, lights/group, wardrobe, sleeping, …), `exactFillRootNode` (Ablade-Fläche),
  `playerTrigger`, `playerTriggerNode`, `playerActionTrigger`, `activationTriggerNode`, `sellTriggerNode`
  sowie `animals/loadingTrigger node`.
- Die Trigger-Shapes in der i3d tragen `trigger="true"` (meist `nonRenderable="true"`).
- FS25: `<triggerMarkers><triggerMarker node="markerMilk" filename="$data/shared/assets/marker/markerIconMilk.i3d"/>`
  setzt das schwebende Symbol über einem Trigger.

## Lichter

Ausgezählt an den 109 Basegame-Placeables mit `<lights>` (`shared/xml/schema/placeable.xsd`). Umsetzung:
`crates/scene/src/placeable/lights.rs`. **Verifiziert** heißt hier: so im Basegame nachgelesen.

```xml
<lights>
    <sharedLight filename="$data/shared/assets/lights/rudolfHormann/light150.xml" linkNode="lightNode01" groupIndex="1" color="1 0 0">
        <rotationNode name="rotationNode01" rotation="0 0 -15"/>
    </sharedLight>
    <lightShape node="glow01" groupIndex="1" intensity="50"/>
    <realLights>
        <low><light node="realLightsLow" groupIndex="1"/></low>
        <high><light node="realLightsHigh" groupIndex="1"/></high>
    </realLights>
    <group name="$l10n_action_placeableLightShed" triggerNode="lightTrigger">
        <sounds><toggle template="lizardFloodLight" innerRadius="50" outerRadius="100" volumeScale="0.2"/></sounds>
    </group>
</lights>
```

- **Verifiziert**: `groupIndex` zählt `<group>` ab 1 und fehlt oft (Vorgabe 1). Die Reihenfolge der Elemente ist frei.
- **Verifiziert**: Eine Gruppe hat `triggerNode` (56-mal), `activateTime`/`deactivateTime` (29-mal, meist 17:30 und 8:20) oder
  `weatherRequiredFlags="NIGHT"` (44-mal).
- **Verifiziert**: `low` und `high` stehen immer zusammen und verweisen in 9 von 10 Fällen auf eine TransformGroup unter
  `lights/realLights`. Das Schema nennt sie „low/high performance profile“, die Sichtbarkeit folgt der Einstellung.
- **Verifiziert**: übliche Lichter sind in `high` Spots (Farbe 0.85 0.85 1, `range` 10, `coneAngle` 130, `dropOff` 4) und schwache
  Punktlichter (0.07 0.07 0.07, `range` 18), in `low` Punktlichter (0.2 0.2 0.2, `range` 18 oder 0.44 0.4 0.4, `range` 7), alle mit
  `clipDistance` 75.
- **Verifiziert**: Trigger tragen `trigger`, `static`, `nonRenderable`, `collisionFilterGroup` 0x20000000 und Maske 0x110000 (35 von 56).
- Lampen-XML: `filename` (i3d), `rootNode@node`, `defaultLight@node`, `rotationNode@name/@node`. **Verifiziert** an der Lage der
  Spots: Licht tritt entlang −Y des `defaultLight` aus (light150, light300, Röhren), Wandlampen leuchten schräg zwischen −Y und +Z.
- **Hypothese**: Eine gesetzte `rotation` ersetzt die Drehung des `rotationNode` (Euler wie in der i3d, Grad).
- **Hypothese**: `color` ersetzt die Farbe der Lampe und wirkt nicht auf die Real Lights.
