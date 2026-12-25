# Wasserflächen (FS25)

Status-Legende wie in `i3d-shapes.md`: **[V]** im Basegame nachgelesen · **[S]** aus dem Shader-Quelltext abgeleitet ·
**[H]** Hypothese, noch nicht im GE oder Spiel geprüft. Quellen: mapUS (`textures/waterplanes.i3d`), mapEU, mapAS,
`$data/shaders/oceanShader.xml`. Umsetzung: `crates/scene/src/river.rs`.

## Zwei Teile je Fläche [V]
| Attribut | Simulation (`waterSimulation`) | Spiegel (`waterInMirror`) |
|---|---|---|
| `static`, `collisionFilterGroup`, `-Mask` | `true`, `0x80000000`, `0x1` | – |
| `objectMask` | – | `0x8000` |
| UserAttribute `onCreate` (scriptCallback) | `Environment.onCreateWater` | – |
| `castsShadows` / `receiveShadows` | `false` / `true` | `false` / `true` |
| `clipDistance` | 1500 (größte Flächen 8500) | wie Simulation |
| Material-Variation | keine (See) oder `flowMap` (Bach) | `simple` |

- Beide liegen an derselben Stelle. In mapEU und mapAS teilen sie sich dieselbe `shapeId`, in mapUS sind es eigene Shapes.
- **[H]** Der Spiegelteil ist die billige Fassung für Fahrzeugspiegel und Reflexionen, `objectMask` blendet ihn sonst aus.
- Die kleinen, schrägen Bachflächen von mapUS (`clipDistance` 50) haben `onCreate`, aber keine Kollision.

## Material [V]
- `customShaderId` = `$data/shaders/oceanShader.xml`, `<Normalmap>` = `$data/maps/textures/shared/water_normal.png`,
  `diffuseColor` 1 1 1 1, `specularColor` 1 1 1.
- Nur Simulation: `<Refractionmap coeff="1" bumpScale="0.01" withSSRData="true"/>`.

| Parameter | See/Fluss | Teich | Bach |
|---|---|---|---|
| `underwaterFogColor` | 0.09 0.14 0.11 1 | gleich | gleich |
| `underwaterFogDepth` | 2.4 2.5 1.3 1 | 0.5 0.9 0.2 1 | 0.5 5 5 1 |
| `depthScale` | 0.4 | 0.2 | 0.01 |
| `uvScaleSpeedDistort` | – | – | 0.25 1 0.75 1 |

## Strömung (`flowMap`) [S]
- Die Normalmap liegt auf `10 · scale · UV`. Das Muster läuft im UV-Raum in Richtung `flowMap.rg · 2 − 1`.
- `uvScaleSpeedDistort` = Skalierung (xy), Durchgänge je Sekunde (z), Versatz je Durchgang in Kacheln (w).
- Ohne eigene Flow-Map gilt Weiß, also Richtung (1, 1). Better GE dreht deshalb die UVs um 45°, sodass (1, 1) flussabwärts zeigt.
  1 m entspricht 0,1 UV. Für Geschwindigkeit v und Kachelgröße W ist z = v / (√2 · w · W).
- **[H]** Richtung und Geschwindigkeit im Spiel, Übergang zwischen Abschnitten, Schwimmen und Auftrieb am Gefälle.
