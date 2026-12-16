# GIANTS-Editor-Programmordner – was für uns nützlich ist

Stand 2026-12-09, untersucht: `C:/Program Files/GIANTS Software/GIANTS_Editor_10.0.14` (aktuell; installiert sind
auch 8.2.2, 9.0.6, 10.0.0–10.0.13, 10.5.1). **[V]** = am Dateiinhalt geprüft, **[H]** = Hypothese.
Nur lesen, nichts ins Repo kopieren (GIANTS-Copyright). Basegame-Gegenstück: `…/Farming Simulator 25/sdk/`
(`xmlDoku/`, `maps/`, `collisionMasks.txt`, `scriptBindingChanges.txt`).

## Inhalt des Ordners
| Pfad | Inhalt | Nutzen |
|---|---|---|
| `editor.exe`, `editor.xml` | Programm + Standard-Einstellungen | Default-Werte (unten) |
| `readme.txt` | Changelog | Verhaltensänderungen je Version (z. B. 10.0.14: „clear fruits“ lässt Steine stehen) |
| `scriptBinding.xml` (524 KB) | **komplette Engine-Lua-API**: 1.064 Funktionen mit Kategorie, Parametern, Beschreibung, dazu alle Enums | Referenz für Semantik (z. B. Density-Modifier) und für die Namen unserer Python-API |
| `ScriptBindingBuiltins.xml` | Lua-Builtins | – |
| `scripts/` | Lua-Skripte des GE, **Klartext** | Werkzeug-Logik zum Nachbauen (Field Toolkit, Environment, …) |
| `shared/shader.gar` | Shader-Archiv: Klartext-Copyright-Zeile, danach verschlüsselt [V Header] | nicht nutzbar (bekannt, siehe terrain.md) |
| `shared/*.dds`, `shared/blueNoise/` | Engine-Standardtexturen | siehe unten |
| `shared/*Flags.xml` | Bit-Namen der Masken | Attribut-Panel, Sichtbarkeitsfilter |
| `shared/font/` | Standard-Schrift der Engine | – |
| `tools/textureTool.exe` | Textur-Konverter; `textureTool.xml` enthält nur einen Quellpfad-Filter | – |
| `d3d12/`, `dstorage*.dll`, `dxcompiler.dll` | Agility SDK, DirectStorage | GE rendert über D3D12 |

## Rendering-relevante Funde

### Wetter-/Tageszeit-Sichtbarkeit (`shared/visibilityConditionFlags.xml`) [V]
`weatherRequiredMask` / `weatherPreventMask` der Nodes nutzen diese Bits:
`SUN 0 · RAIN 1 · HAIL 2 · SNOW 3 · CLOUDY 4 · DAY 5 · NIGHT 6 · SPRING 7 · SUMMER 8 · AUTUMN 9 · WINTER 10`.
`viewerSpatiality*`: `INTERIOR 0 · EXTERIOR 1 · IN_VEHICLE 2 · OUT_VEHICLE 3 · LIGHTS_PROFILE_LOW 4 · LIGHTS_PROFILE_HIGH 5`.

- **GE-Vorschau** (Environment-Toolkit, `MapToolkitEnvironment.lua`): Tag = `DAY | SUN` (0x21), Nacht = `NIGHT`
  (0x40), Tag von Minute 340 bis 1140 (05:40–19:00), Jahrestag 300; gesetzt per `setEnvironmentSettings`.
- mapUS: `weatherRequiredMask="0x40"` (nur nachts) an **3.110** Nodes – v. a. `LOD*`/`glass`/`emissiveShape`-Shapes,
  `light`/`realLights*`/`illum`-Gruppen, Spotlights. Häufigste Prevent-Masken: 0x408 (Schnee|Winter) 977×,
  0x400 (Winter) 903×, 0x608 (Herbst|Winter|Schnee) 764×.
- **Empfehlung:** Sichtbarkeitsfilter im Renderer mit einer „aktuellen Maske“ (Standard Sommertag:
  `DAY|SUN|SUMMER`): Node unsichtbar, wenn `required & ~aktuell ≠ 0` oder `prevent & aktuell ≠ 0` [H: Engine-Regel,
  naheliegend aus den Namen]. `render_sync.rs` wertet die Masken für `instance.visibility` aus (Nachtbeleuchtung bleibt
  am Tag aus, verifiziert an T14c), blendet Nodes aber nicht aus. Umschalter Tag/Nacht/Jahreszeit im Ansicht-Menü wäre billig.

### Objekt-Masken (`shared/objectMaskFlags.xml`) [V]
`7 SHAPE_VIS_MIRROR · 8 SHAPE_VIS_WATER_REFL_VERYHIGH · 9 SHAPE_VIS_WATER_REFL · 15 SHAPE_VIS_MIRROR_ONLY ·
24 LIGHT_VIS_WATER_REFL_VERYHIGH · 25 LIGHT_VIS_WATER_REFL · 31 LIGHT_VIS_MIRROR`. 0x8000 (nur im Spiegel) blenden
wir schon aus. Bits 8/9 könnten später steuern, was die Wasserreflexion zeigt.

### Kollisions-Masken (`shared/collisionMaskFlags.xml`) [V]
Bit-Namen + Beschreibungen (0 DEFAULT, 1 STATIC_OBJECT, 2 CAMERA_BLOCKING, … 8 TERRAIN, 11 TREE, 12 BUILDING,
13 ROAD, 16 VEHICLE, 29 TRIGGER, 31 WATER …), `defaultMask 0xfe3ffb83` und benannte **Presets** (Gruppe + Maske).
→ Attribut-Panel: Bit-Checkliste mit Namen und Preset-Auswahl statt nur Hex.

### Standardtexturen (`shared/`) [V Header, H Zweck]
| Datei | Format | Zweck |
|---|---|---|
| `default_env.dds` | Cubemap 256², BC6H (HDR), 6 Mips | Standard-Umgebungskarte → Kandidat für unser IBL/Ambient-Fallback |
| `preintegratedpointlight.dds`, `…spotlight.dds` | 64², 1 Kanal | vorintegrierte Licht-LUTs |
| `blueNoise/*` | 64², LDR/HDR, Array | Dithering/TAA-Rauschen |
| `baseCloudPacked`, `cloudErosionPacked`, `cloudCoverageNoise`, `cloudTypeAtlas`, `cirrusClouds` | 3D/2D | Volumenwolken |
| `starmap`, `moon_diffuse`, `lensFlare*` | – | Himmel |

### Environment / Beleuchtung (`scripts/map/mapToolkit/plugins/MapToolkitEnvironment.lua`) [V Skript]
Licht kommt aus der Map-`environment.xml` (`environment.lighting.*`, Kurven mit `key`-Elementen). Pflicht-Elemente:
`sunRotation, moonBrightnessScale, moonSizeScale, sunIsPrimary, sunBrightnessScale, sunSizeScale, asymmetryFactor,
primaryExtraterrestrialColor, secondaryExtraterrestrialColor, primaryDynamicLightingScale, lightScatteringRotation,
autoExposure, colorGrading`. Die Sonne ist der Node `sun` unter der Scene-Wurzel. Die Auswertung (`Lighting.lua`,
`Daylight.lua`) liegt im Basegame (`dataS.gar`, verschlüsselt) → für einen GE-nahen Look müssten wir die Kurven
selbst interpolieren (Zeitpunkt wählbar wie im GE-Toolkit).

### Weitere Skripte
- `map/mapToolkit/` (seit 10.0.12): `MapToolkit.lua` (Fenster mit Tabs + Validierungsliste), Plugins **Field**
  (→ `docs/plans/field-toolkit.md`), Environment, AI, Placeable, Utils, Validate; Utils `FoliageUtil` (liest
  FoliageMultiLayer/FoliageType/foliageState aus i3d und Foliage-XMLs – gleiche Sicht wie unsere foliage.md),
  `DensityUtil` (Malen entlang Splines), `MapOverviewGenerator` (Übersichtskarte/Icons), Übersetzungen `l10n/` (de/en/fr/pl).
- `map/seasons/generateMask.lua`, `SeasonControl.lua` – Saisonmasken; `camera/saveBillboards.lua`,
  `saveTreeBillboards*.lua` – erzeugt Billboard-Atlanten (Bäume/Foliage), Referenz für Impostor-Erzeugung.
- `map/checkClipDistances.lua` – prüft Sichtweiten; `map/terrain/*` – Terrain per Spline höhen/malen, Objekte setzen.
- Ältere Versionen: `scripts/map/farmlandFields/fieldToolkit.lua` (10.0.0–10.0.11) = Vorläufer des Field-Plugins.

### Engine-API (`scriptBinding.xml`) – Density-Maps [V Enums]
`DensityIndexCompareMode UPDATE 0 / KEEP 1 / ZERO 2` (Typindex beim Setzen ändern / behalten / auf 0),
`DensityValueCompareType ALWAYS 0 / EQUAL 1 / GREATER 2 / BETWEEN 3 / NOTEQUAL 4 / NOTBETWEEN 5`,
`DensityCoordType POINT_POINT_POINT / POINT_VECTOR_VECTOR`,
`DensityRoundingMode INCLUSIVE 0 / NEAREST 1 / NEAREST_EXPAND 2 / VERTEX_INCLUSIVE 3 / VERTEX_NEAREST 4 /
VERTEX_NEAREST_EXPAND 5` – welcher Modus beim Polygon-Füllen Standard ist, ist offen [H] (wichtig für pixelgenaues
Nachbauen, siehe Field-Toolkit-Plan, GE-Test).

### Standardwerte (`editor.xml`) [V]
Undo-Stapel 25, Raster aus (24 Unterteilungen, 1 m), Kamera `nav_translation_scale 0.05`,
`nav_rotation_scale 0.004`, Gizmo-Größe 10, Terrain-Pinsel Radius 5 / Deckkraft 1 / Härte 0,5.
