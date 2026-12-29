# GIANTS-Shader-XMLs (`$data/shaders/*.xml`) und Baum-Shader

Stand 2026-12-12. **[V]** = verifiziert (Sweep/Test an Basegame-Daten), **[H]** = Hypothese.
Code: `crates/assets/src/shader_xml.rs` (Parser, Material-Auflösung, Halbkugel-Oktaeder-Formeln, Präprozessor),
`crates/app/src/textures.rs` (`ShaderCache`, `shader_render`, `material_desc`), `crates/render/src/shaders/mesh.wgsl`
(Shader-Familien), Material-Fenster `crates/app/src/panels/material.rs`.
Tests: `cargo test -p assets --test shaders` (Baum-Shader, Material-Auflösung, ALPHA_TESTED),
Sweep `cargo test -p assets --release --test shaders -- --ignored --nocapture`, App: `cargo test -p app --release textures::`.

## Allgemeine GSL-Übersetzung

Aufbau und Prüfung: [docs/plans/shader-uebersetzer.md](../plans/shader-uebersetzer.md). Was die Engine um die
CodeInjections herum bereitstellt, belegt an den Shader-Dateien:

- **[V]** Alle Einfügepunkte einer Stufe teilen sich einen Funktionsrumpf (`ghostShader`: `mMask` aus `START_FS` in
  `FINAL_POS_FS`). Funktionen wie `GET_POSITION_VS` haben einen eigenen Rumpf mit Rückgabewert.
- **[V]** Positionen sind relativ zur Kamera: `worldPosition + invViewMatrix[i][3]` ergibt die Weltposition.
  `instance.modelMatrix` und `invViewMatrix` sind `float3x4`.
- **[V]** Überblendete Materialien liefern vormultipliziertes Alpha. `translucentLightingScale` dimmt gestreutes Licht,
  `reflectingLightingScale` Spiegelungen; `oColor.a = 0` ergibt additives Leuchten.
- **[V]** `ALPHA_TESTED` setzt die Engine selbst, Shader können es entfernen (`glowShader`, Variante `alphaTestDisable*`).
  `ALPHA_MAP_TEXTURE`/`ALPHA_MAP_CHANNEL` benennen die Alpha-Quelle.
- **[V]** `cShared0` Windstärke, `cShared1/2` Windrichtung, `cShared3` Jahreszeit (0–4, Beginn Juni), `cShared4` Schnee,
  `cShared5` Nässe. `instance.visibility` ist das Ergebnis der Wetter-/Tageszeitbedingung der Node.
- **[V]** `alphaForceMode="use"` schneidet immer aus. **[H]** Wirkung von `ignore`.

### Ablauf des Basisshaders (Verhalten der Engine 10.0.14, eigene Umsetzung in `base.gsl`)

- Reihenfolge der Einfügepunkte: gemeinsame Variablen → Parallax → Normale → Grundfarbe → Glanz → Klarlack → Nässe →
  Verdeckung → Materialwerte → Alpha → Licht → Leuchten → Umgebung. Im Vertex-Shader: Welt → Bildschirm → Normalen.
  Test `insertion_points_follow_engine_order`, dazu 23 Abhängigkeiten aus den Basegame-Shadern
  (`base_shader_order_matches_data_flow`).
- `facing` = 1 − N·V (0 frontal, 1 am Rand). `getFresnel` potenziert `facing` direkt.
- Nässe: Startwert −1 (= nicht gesetzt). Porosität ohne Angabe = Rauheit. Abdunkelung höchstens auf 25 %, Metall gar nicht.
  Dichte Flächen werden glatter als poröse, rauer als trocken wird nichts.
- Klarlack: F0 0,04, nimmt der Basisschicht beim Ein- und Austritt Licht weg (Quadrat). Im Umgebungslicht einmal.
- Parallax: Bump-Tiefe · 0,035 · 2 als UV-Weg, 6 bis 24 Schritte je nach Blickwinkel, danach Halbierung. Bezugshöhe 0,5.
- Durchsichtig: Alpha dämpft Streulicht zwischen `ALPHA_FS` und `POST_ALPHA_FS`. Was `EMISSIVE_FS` schreibt, wird nicht
  mehr gedämpft.

## Placeable-Shader zur Laufzeit

**[V] Varianten und Materialdaten.** `cargo test -p app placeable_ -- --nocapture` durchläuft die
Basis und alle 43 benannten Varianten des installierten `placeableShader.xml` mit und ohne Blending.
Der Test prüft aktive Parameter, Texturen und Naga-Validierung einzeln und kombiniert. Er fordert
ein erzeugtes Programm für alle 348 Placeable-Materialien der lokalen mapUS. Weitere Tests ändern
eine Mod-XML und ein relatives Include, setzen Parameter pro Subset und prüfen Undo.
Ohne lokale Referenzdateien entfällt der Basegame-Test.

**[V] GPU-Test.** `cargo test -p app placeable_gpu -- --ignored --nocapture` benötigt FS25 und einen
Adapter mit Textur-Binding-Arrays. Unter Windows lässt sich mit `$env:WGPU_BACKEND='dx12'` oder
`$env:WGPU_BACKEND='vulkan'` das Backend wählen. Der Test zeichnet Testgeometrie mit Original-Defaulttexturen
und liest HDR-Pixel zurück. Er prüft auf ungültige Zahlen und auf eine sichtbare Änderung bei
`placeableColorScale`. Die Tests liefern keinen pixelweisen Vergleich mit dem GIANTS Editor.

### Woher die Vorschau ihre Daten bezieht

| Bereich | Umsetzung |
|---|---|
| GSL → WGSL | `crates/render/src/gsl.rs` wertet aktive Zweige und direkte Includes aus. Übersetzt werden u. a. die gewählte Positionsfunktion, Rotationen, Farb- und Glanzformeln, HSL, Moos- und Schneemasken, nasse Normalen, Quaternionrotation und Abschnittsberechnungen. Gleiche Funktionen und Blöcke werden im kombinierten Shader zusammengefasst. |
| Geometrie | UV1, Vertexfarbe und generisches Attribut kommen aus den Shapes. Der Renderer übergibt sechs mögliche Instanzparameter pro Subset auch für Referenzobjekte. Schatten und Auswahl verwenden dieselbe Verformung. |
| Material | Bis zu 16 Parameter und acht zusätzliche Texturen pro Programm. `alphaMap` nutzt den regulären Maskenslot. Der Materialpuffer kann unabhängig vom Programm aktualisiert werden. |
| Animation | DX10-DDS mit RGBA16F. Die ersten beiden Array-Ebenen der höchsten Auflösung liegen untereinander in einer Textur. Der Shader interpoliert horizontal zwischen Keyframes und liest Position und Orientierung am Zeilenzentrum. `prevScrollPos` ist in der Diagnose auswählbar. |
| Terrain | Die Terrain-VT-Varianten verwenden die Höhe und die gemeinsame Oberflächenabfrage des Terrain-Renderers einschließlich Layern und Feldboden. Ohne Terrain entfällt die Überblendung. |
| Bedienung | **Ansicht → Placeable-Vorschau** enthält Wetterregler und Diagnoseansichten. Für flüssige Animation **Kontinuierlich rendern** aktivieren. **Ansicht → Texturen und Shader neu laden** setzt die Caches auch für Referenzmaterialien zurück. |

**[H] Grenzen.** Engine-Eingaben, Projektionen, Fragment- und Vertex-Verknüpfungen werden teilweise durch
Rust und WGSL bereitgestellt. Die Vorschau verwendet eine feste Windrichtung, eine geschätzte Terrainrauheit
und Nässe ohne Regenabschattung. Der Editor hat keinen Bewegungsvektor-Pass oder vollständiges Skinning.
Die Regler beeinflussen Placeables, andere Shader behalten ihre eigenen Wetterregeln.
Neue Syntax in übersetzten Blöcken kann zur Standardvorschau mit Logmeldung führen. Änderungen an manuell
angebundenen Einfügepunkten, verschachtelte Includes oder komplexe Makros können eine Anpassung erfordern.
Für die optische Prüfung offen sind insbesondere die UV-Orientierung von Masken, Windrichtung, Höhenübergänge,
Animationsindizes und die Übereinstimmung der Beleuchtung.

## Aufbau [V: Sweep über alle 78 Shader-XMLs des Basegames, 0 unbekannte Elemente]
Wurzel `<CustomShader version="5">` (UTF-8 mit BOM), optional `description`, `shaderType` (`FOLIAGE`, `TERRAIN`, …).
Sweep: 500 Parameter (`float` 157, `float2` 70, `float3` 54, `float4` 219), 201 Texturen, 325 Varianten,
1.080 Code-Injektionen.

| Element | Attribute / Inhalt |
|---|---|
| `Groups/Group` | `name`, `define` – Gruppe schaltet ein Präprozessor-Define. Gruppe `base` ist implizit (nie deklariert) immer aktiv. |
| `ParameterTemplates/ParameterTemplate` | `id`, `filename` (nur vehicleShader: `brandColor` → `$data/shared/brandMaterialTemplates.xml`) |
| `Parameters/Parameter` | `name`, `target` (= Variable im Code, im Basegame immer = `name`), `type` (`float`, `float1`–`float4`), `group`, `defaultValue` (kann mehr Komponenten als der Typ haben, z. B. `float2` mit `"8 8 0 0"`), `minValue`, `maxValue`, `description` (`\n` literal), selten `arraySize` + Kinder `<Default index="i">wert</Default>` (4×), `template`, `perShapeInstance="true"` |
| `Textures/Texture` | `name`, `group` (fehlt 25× → base), `type` (fehlt = 2D; `2dArray` 42, `buffer` 8, `cube`, `2d_uint`), `defaultColorProfile` (`sRGB`/`linearRGB`), `defaultFilename` (z. B. `$data/shared/default_alpha.png`), `description`, `isBindless`, `isOptional`, `defaultWrap`, `template` |
| `UvUsages/UvUsage` | `textureName`, `uvType` (`uv0`–`uv2`, `custom`, `worldspace`), `uvScale` – auch je Variante |
| `VertexAttributes/VertexAttribute` bzw. `IgnoredVertexAttribute` | `name`, `group` |
| `Variations/Variation` | `name`, `groups` (Leerzeichen-Liste, meist mit `base`), `description`, optional `UvUsages`, optional **Code-Text (CDATA) mit `#define`s** (z. B. vertexPaintShader: `#define ALPHA_MAP`). 420 Varianten-Gruppen ohne `<Group>`-Eintrag (kein Define, schalten nur Parameter/Texturen frei). |
| `LodLevel` | `startDistance`, `alphaForceMode` (`use` 17×, `ignore`), `subsequentPassForceMode`; Kind `CodeInjections/CodeInjection position="…"` mit CDATA-Code (HLSL-artig) an benannten Stellen des GIANTS-Basisshaders (`CONFIG_DEFINES`, `OBJECT_PARAMETERS`, `START_FS`, `ALPHA_FS`, `GET_NORMAL_FS`, `POST_GET_WORLD_POSE_VS`, …). Gemeinsame Funktionen: `sharedFunctions*.gsl`. |

Der Parser hebt alles auf (Attributlisten, unbekannte Elemente roh, Code als Text); die XML wird nie geschrieben.

## Material ↔ Shader [V an Basegame-i3ds, Auflösung siehe `shader_xml::resolve`]
- `Material customShaderId` → `<File>` (Shader-XML), `customShaderVariation` → `<Variation name>`.
- Aktive Gruppen = `base` + `groups` der Variante (unbekannte/fehlende Variante → nur `base`); Defines = `define` der
  aktiven Gruppen, + `ALPHA_BLENDED` bei `alphaBlending="true"` [H: Name aus den `#if`-Abfragen der Shader].
- Danach Präprozessor über den Code-Text der Variante und `CONFIG_DEFINES` der ersten LodLevel
  (`preprocess_defines`: `#define/#undef/#if/#ifdef/#ifndef/#elif/#else/#endif`, `defined()`, `!`, `&&`, `||`;
  Vergleiche wie `GPU_PROFILE >= …` gelten als falsch). Ergebnis z. B. `SEASONAL ALPHA_TESTED`.
- `<CustomParameter name value>` überschreibt `defaultValue` des gleichnamigen Parameters der aktiven Gruppen
  (oak: `seasonalTintIntensity="0.10 0.10 0.20"`, Billboard: `aabbCenter`, `aabbHalfExtent`).
- `<Custommap name fileId>` belegt die gleichnamige `<Texture>`; ohne Custommap gilt `defaultFilename` [H].
- Material-Fenster: Abschnitt „Benutzerdefinierter Shader“ (Datei, Darstellungsfamilie, Variante als Auswahl aus der
  XML, Defines, Parameter mit Default/Override – Bearbeiten per `Command::SetCustomParameter` (neues Element nach dem
  letzten `<CustomParameter>`, sonst zuerst; Undo byte-identisch), Zurücksetzen entfernt das Element). Variante wechseln
  = `SetAttribute customShaderVariation`. Custom-Maps werden angezeigt. Für `snowHeapShader` unterstützt das Fenster
  auch das Zuweisen und Zurücksetzen der Textur über `Command::SetCustomMap`.

## Shader-Familien im Editor-Renderer
Auswahl über den Dateinamen (`ShaderFamily::from_filename`), Erweiterung: Familie + Zweig in `mesh.wgsl`.

| Familie | Shader | Darstellung |
|---|---|---|
| Standard | kein Custom-Shader | PBR aus Diffuse/Normal/Gloss |
| TreeBranch | `treeBranchShader.xml` | Maske, Jahreszeiten-Atlas, Rückseitenlicht (unten) |
| BillboardOctahedron | `billboardSemiOctahedronShader.xml` | Impostor (unten) |
| FruitGrowthFoliage | `fruitGrowthFoliageShader.xml` | Foliage: Ausschnitt `alphaMap`/`mMaskMap`, `BILLBOARD*` 8-Ansichten-Quad, `PLANT_ROTATION` (siehe foliage.md) |
| VertexPaint | `vertexPaintShader.xml` | Projizierte Terrain-Decals: zweite Oberflächenschicht, Alpha-Maske und Alpha-Verlauf |
| Puddle | `puddleShader.xml` | Nässeabhängige Decals bleiben in der trockenen Ansicht ausgeblendet |
| SnowHeap | `snowHeapShader.xml` | Schnee und Eiszapfen bleiben in der schneefreien Ansicht ausgeblendet |
| Ocean | `oceanShader.xml` | Animierte Wasserflächen mit Brechung und Reflexion im separaten Wasserpass |
| Generic | alle anderen | PBR; `ALPHA_MAP`: Alpha = `alphaMap.r`, aber nur wenn der Shader ausschneidet (`ALPHA_TESTED`) oder blendet |

Ausschnitt (Alpha-Test 0,5): `ALPHA_TESTED` nach `CONFIG_DEFINES` (Baum-Shader: `SEASONAL` bzw. `TREE`; placeableShader:
`ALPHA_MAP` ohne Blending [V: Test `alpha_map_alpha_test_follows_config_defines`]) **oder** die bisherige Heuristik
„Diffuse-Alpha genutzt“ – letztere nur, solange das Alpha aus der Diffuse Map kommt.

## snowHeapShader (Schnee und Eiszapfen)

- **[V, Shader-XML]** Die Basis und die Variante `icicle` haben keine `<Parameter>`-Einträge. Beide deklarieren
  die lineare Custom-Map `mSparklesNormal` mit der Standarddatei `$data/shared/sparkles_normal.png`. Eine eigene
  Datei wird als `<Custommap name="mSparklesNormal" fileId="…"/>` im Material gespeichert. Zurücksetzen entfernt
  den Eintrag und stellt die Standardtextur wieder her. `icicle` setzt das Define `ICICLE`.
- **[V, Shader-XML und Test an `mapUS.i3d`]** `VS_END` verschiebt die Geometrie in beiden Varianten bei
  `cShared4 < 1` aus dem Bild. Better GE nutzt dafür in der schneefreien Ansicht den ausgeblendeten
  Materialpass. Der Test prüft `snow_mat` und `icicles_mat`. Der visuelle GE-Vergleich ist offen.
- **Optionaler Debug-Modus** für die Vorschau von Schneedächern bei verschiedenen Höhen. Die XML berechnet
  `snowLevel = min(cShared4 / 5, 1)` und verschiebt die Vertices um
  `(2 * vertexColor.rgb - 1) * (1 - snowLevel²)`. `cShared4` ist eine Laufzeitvariable des Spiels.

## vertexPaintShader (projizierte Terrain-Decals)

- **[V, Shader-XML und Basegame-Texturen]** `roadSigns_mat` in `infrastucture.i3d` verwendet eine Diffuse Map
  mit durchgehend deckendem Alpha und eine separate lineare `alphaMap`. Deren Rotkanal enthält die Lücken
  und Abnutzung der Markierungen. `mainRoad*`-Materialien nutzen separate Masken für die Straßenränder.
- **[V, Shader-XML]** `mBlendedDiffuse` wird in Weltkoordinaten mit `uvScale.xy` auf der Ebene der dominanten
  Normalenachse abgetastet. R und G der Vertexfarbe bestimmen den Mischfaktor
  `saturate((1.01 * R - mBlendedDiffuse.a) / (0.01 + G))`. `ALPHA_GRADIENT` multipliziert das Material-Alpha
  mit `saturate((A + mBlendedAlpha.r + alphaShift - 1) / alphaShift)`. A kann größer als 1 sein.
- Der Projektionspass übernimmt beide Formeln, die separate Maske und die zusätzliche Normale. Für
  `NORMAL_TERRAIN_FORMAT` liefert Blau der Detailnormale auch die Glätte. Nicht nachgebildet sind u. a. Parallaxe,
  Schnee, Nässe und `mBlendedSpecular` der Varianten ohne Terrain-Format. Die GE-Bildübereinstimmung ist offen.
- **[V, Shader-XML]** `SURFACE_WETNESS_OPACITY` und `SIMPLE_PUDDLE` bestimmen die Deckkraft über
  `cWetness`. In mapUS verwendet `roadWetness_mat` eine fast schwarze Diffuse Map als Teil dieses Effekts.
  Der Editor zeigt trockenes Sommerwetter und blendet diese Nässe-Decals sowie `AUTUMN`-Decals aus.

## oceanShader (Wasserflächen)

- **[V, Shader-XML und mapUS]** `textures/waterplanes.i3d` verwendet `oceanShader.xml` mit `water_normal`.
  `waterSim_mat`: `underwaterFogColor = 0.09 0.14 0.11 1`, `underwaterFogDepth = 2.4 2.5 1.3 1`,
  `depthScale = 0.4`, `Refractionmap bumpScale = 0.01`. Bäche nutzen die Variante `flowMap`, eine lineare
  Richtungs-Textur in UV0 und den Parameter `uvScaleSpeedDistort`.
- Der Viewport rendert das Wasser nach der opaken Szene und vor transparenten Meshes. Es liest deren HDR-Farbe
  und Reverse-Z-Tiefe für Brechung, Trübung und Uferübergang. Normal-Maps animieren die Wellen, Fresnel gewichtet
  die Reflexion. Bei `withSSRData` nutzt der Editor eine kurze Screen-Space-Abtastung, wenn die Reflexion
  sichtbar beiträgt. `disableSSR` und `simple` verwenden die Himmelsreflexion.
- Der Frustumtest für Wasser verwendet zusätzlich die gedrehte Mesh-Box. Bei MSAA geht das Resolve der opaken Szene
  direkt in die Brechungstextur. Die Wellenanimation verwendet die Zeit des aktuellen Frames und läuft damit bei
  Viewport-Bewegung und bei kontinuierlichem Rendern.
- Wasserflächen mit `objectMask="0x8000"` in der Basegame-Gruppe `waterInMirror` sind abgesenkte Kopien.
  Der Editor blendet diese Kopien im Hauptviewport aus. In der XML-Auflösung bleiben die Simulations- und
  Schaumparameter einsehbar. Die laufende GIANTS-Flachwassersimulation und ihr Schaum sind im Editor offen.

## treeBranchShader (Baum-LOD0-Laub)
Basegame-Bäume: 66× Variante `SEASONAL`, 12× `SEASONAL_FLOWERS`, 21× ohne Variante (Alpha aus Diffuse-Alpha).
- **Silhouette [V]:** Nicht im Diffuse-Alpha (oakBranch: BC1, kein Alpha), sondern in `mMaskMap` (BC7, Custommap):
  R = Äste (0/1), G = Blattwachstum (0,5…1 im Blatt), B = Zufallswert je Blatt. `getSeasonalBranchesLeaves`
  (`sharedFunctions_fs.gsl`): im Sommer `alpha = R + G`, `leavesMask = clamp(2·G)`, Diffuse =
  `lerp(Äste, Sommerfarbe, leavesMask)`. `CONFIG_DEFINES`: `SEASONAL` → `ALPHA_TESTED`.
  Test `tree_branch_material_cuts_out_leaves` (roter Test vor dem Fix): unter den Dreiecks-Schwerpunkten der
  18.732 Laub-Dreiecke (oak_stage05 `LOD0Attachments`) sind 74,7 % der Maske deckend, die Maske insgesamt nur 38,6 %.
- **Diffuse = 2×2-Jahreszeiten-Atlas [V an den Quadranten-Mittelfarben von oakBranch, oakBranchLOD1, oak_stage05LOD]:**
  im Bild (Zeile 0 oben) oben links Frühling (hellgrün), oben rechts Sommer (dunkelgrün), unten links Herbst (orange),
  unten rechts Äste/Winter (grau-braun). Im Shader: `mUV·0.5 + (0.5,0)` Winter, `(0,0.5)` Frühling, `(0.5,0.5)` Sommer,
  `(0,0)` Herbst – das passt nur mit **V nach oben** (GIANTS-UV wie in der `.i3d.shapes`, Bildzeile 0 bei v = 1) →
  GPU-UV (v' = 1 − v): Sommer `uv'·0.5 + (0.5, 0)`, Äste `uv'·0.5 + (0.5, 0.5)`. Masken/Normal/Gloss: volle UV.
- Licht: `diffuse = N·L > 0 ? N·L : saturate(−N·L·backfaceDiffuseScale.x + .y)` (Default 0,35 / 0); Rückseiten-
  Normale nur bei `isBackFaceNormalFlipped > 0` umdrehen (Default 0). Metalligkeit 0. Wind, Schnee, Nässe, Jahreszeiten-
  übergänge (`cShared3`), `seasonalTintIntensity` (Zufall je Baum) sind nicht umgesetzt – der Editor zeigt Hochsommer.

## billboardSemiOctahedronShader (Baum-LOD1-Impostor)
Basegame: 53× `treeSeasonal`, 17× `tree`, 12× `treeSeasonalFlowers`. Custommaps `billboardDepth` (BC4), `mMaskMap`
(BC7), `mSeasonalCurve` (1024×1, DDS-Format 115 = G32R32F, Jahreszeiten-Kalibrierung, nicht gelesen).
- **Mesh:** Achteck in der lokalen XY-Ebene (9 Vertices), Vertex-Farbe R = Stamm. Der Vertex-Shader ignoriert die
  Positionen und baut das Quad aus der **UV** (GPU-UV, v' = 0 oben): `pos = aabbCenter + x·(u−½)·2·hx + y·(v'−½)·2·hy`,
  `z = Richtung Pivot→Kamera` (Objektraum), `x = normalize(up × z)` (= rechts im Bild), `y = normalize(x × z)` (unten).
- **Kachelwahl [V Formel aus dem Shader-Code]:** Kamera im Objektraum (Modellmatrix · Translation `aabbCenter`),
  `y = max(y, 0)` (nur obere Halbkugel), `d = normalize`. Halbkugel-Oktaeder:
  `o = d / (|x|+|y|+|z|)`, `uv = ((o.x+o.z), (o.z−o.x))·½ + ½`, Raster `g = uv·(N−1)`, N = `atlasGridSize` (8).
  Rückweg (Kachel → Richtung): `x = u−v`, `z = u+v−1`, `y = 1−|x|−|z|`. Kacheln: `floor(g)` + Nachbar
  (`ceil(fx−fy)` ? rechts : oben) + diagonal, Dreiecksgewichte `(min(1−fx,1−fy), |fx−fy|, min(fx,fy))` (Summe 1).
  Rasterecken = horizontale Ansichten ((0,0): von −Z, (7,7): +Z, (7,0): +X, (0,7): −X), Mitte = von oben.
  Je Kachel projiziert `virtualPlaneUV` den Vertex auf die Ebene der Kachelrichtung (`plane_x = normalize(n × up)`,
  `plane_y = normalize(plane_x × n)`), Pivot-Strahl ×20 (fast orthografisch).
- **Zeilen-Orientierung [V]:** Der Shader läuft mit `FLIP_TEXCOORD_Y`: Rasterzeile 0 liegt **unten** im Bild
  (Bildzeile N−1−fy); in der Kachel ist u = Betrachter-rechts, oben = oben. Test `impostor_tiles_match_lod0_silhouette`:
  Projektion der LOD0-Geometrie in jede der 64 Kacheln trifft im Mittel zu 80,9 % (schlechteste Kachel 78,1 %) deckende
  Maskentexel, ohne Spiegelung nur 69,3 %. Gestützt durch den Normal-Atlas (Objektraum): mittlere Normale der Kachel
  (0,0) = −Z, (7,7) = +Z, (7,0) = +X, (0,7) = −X, Mitte = +Y. Jahreszeiten-Quadranten wie beim Laub (Shader-Offsets
  Frühling (0,0), Sommer (0.5,0), Äste (0.5,0.5), Herbst (0,0.5) mit `FLIP_TEXCOORD_Y` → gleiche Bildlage).
- **Alpha:** `treeSeasonal`: Maske R + G (wie Laub); `tree`: Diffuse-Alpha. Ausschnitt `alpha < alphaClamp` (0,5),
  optional Dithering (`alphaDithering`, nicht umgesetzt).
- **Normale:** `normalize(normalMap − 0.5)` im Objektraum, mit der Modellmatrix in die Welt (kein Tangentenraum).
- **Licht:** `diffuse = backfaceDiffuseScale.y · saturate(N·L > 0 ? N·L : −N·L·backfaceDiffuseScale.x)` (0,35 / 1).
- **Tiefe:** `billboardDepth` (0…1 um die Ebene, ±`aabbHalfExtent.z`) dient der Parallaxe (`cParallaxValue`) und
  einer Pixeltiefe (`setDepthLessEqualOutput`, Ebene um `aabbHalfExtent.z` zur Kamera geschoben). Nicht umgesetzt [offen]:
  der Editor zeichnet die Ebene durch `aabbCenter` ohne Pixeltiefe.

## Renderer-Umsetzung
- Material-Pass `Impostor` mit eigenen Pipelines (`vs_billboard`/`fs_billboard`, doppelseitig, Alpha-Test im Shader);
  Standard-Meshes (`vs_mesh`/`fs_mesh*`) tragen dadurch keine Impostor-Varyings/Register (erste Fassung mit gemeinsamem
  Shader kostete ~35 % FPS in Mesh-lastigen Ansichten).
- Alle Kachel-/Textur-Zugriffe von Hand entrollt (keine Schleifen, FXC/DX12), Texturen per `textureSampleGrad`.
- FPS (Release, VSync aus, mapUS, 2018×1235): Startansicht `persp` 559 → 394 (nahe LOD0-Kronen: ausgeschnittenes Laub
  = viel Überzeichnung ohne Early-Z), Baum nah 315 → 240, Mitteldistanz 344 → 380, Wald-Übersicht 254 → 272.

## Schatten-Proxys [H]
Baum-i3ds haben neben `LOD0`/`LOD1` einen `proxyMesh` (+ `branch`) mit `renderedInViewports="false"`
`castsShadows="true" receiveShadows="false"`, außerhalb der LOD-Distanzliste (→ sonst immer sichtbar). Basegame:
~500 Shapes mit `renderedInViewports="false"` + `castsShadows="true"`; die 3.108 Terrain-Decals haben
`castsShadows="false"`. Baum-`LOD0` (+ `LOD0Attachments`) haben `castsShadows="false"`, `LOD1` (Impostor) `true`
→ den Schatten der nahen Bäume liefert der Proxy. Editor: `renderedInViewports="false"` **und** `castsShadows="true"`
zeichnet **nur im Shadow-Pass** (`SceneInstance::shadow_only`, nicht anklickbar), Decals unverändert. In
Referenzdateien mit Impostor gilt der Proxy nur im LOD0-Bereich (`[0, Beginn LOD1)`), dahinter wirft der Impostor
(`references::limit_shadow_proxies_to_lod0`, eigene Festlegung gegen doppelte/teure Schatten ferner Bäume).
GE-Verhalten offen (GE-Test).

## Sonne und Schatten (Editor-Renderer)
Code: `crates/render/src/shadow.rs` (Mathematik, Tests), `shadow_gpu.rs` (Shadow Map, Pässe), `sun_shadow` in
`shaders/common.wgsl`; Sonne: `scene::MapDocument::sun_light`.
- **Sonne [V an mapUS]:** erstes sichtbares `<Light type="directional">`, bevorzugt `name="sun"`. Richtung zur Sonne =
  lokale **+Z**-Achse der Weltmatrix (GIANTS-Lichter strahlen entlang −Z); mapUS `rotation="-47.2604 -28.1861 0"` →
  (−0,321, 0,734, 0,598), 47° hoch. Farbe = `color`; Intensität fest (`DEFAULT_SUN_INTENSITY` 1,0, vorher 1,5 – an
  der Händlerfläche so gewählt, dass besonnter Asphalt etwa der Texturfarbe entspricht). Ohne Sonne: Standardrichtung.
- **Himmel:** Ein sichtbares Richtungslicht aktiviert den Himmel im schattierten Viewport, wenn die Szene ein Terrain
  hat. Sonst ist der Hintergrund gleichmäßig grau wie im GE (168/255).
  Ein Hintergrunddreieck mit Reverse-Z-Tiefentest zeichnet nur freie Pixel. Sonnenscheibe, Licht und Schatten
  verwenden dieselbe Weltrichtung. Sonnenhöhe und Lichtfarbe steuern Horizont, Dunst und Wolkenfarbe.
  Die Wolkenschicht ist prozedural und wie der Himmel an der Blickrichtung ausgerichtet.
- Attribute der mapUS-Sonne (nur gelesen, Richtwerte): `castShadowMap`, `depthMapResolution="2048"`,
  `shadowFarDistance="1000"`, `numShadowMapSplits="5"`, `shadowMapSplitDistancesParameter="0.9"`,
  `shadowExtrusionDistance="200"`, `depthMapBias`/`depthMapSlopeScaleBias`.
- **Bei Kamerabewegung** wird nur die nächste Kaskade jedes Mal neu gezeichnet. Die übrigen haben 10–15 % Rand und bleiben
  gültig, bis der Blick ihn verlässt (`Cascade::covers`) oder sich die Szene ändert.
- **Cascaded Shadow Maps:** 4 Kaskaden (Depth32Float-Array), Grenzen log/linear gemischt (λ 0,9), Schattendistanz
  einstellbar (Standard 400 m). Je Kaskade Ortho-Projektion um die Bounding-Sphere des Frustum-Abschnitts (Größe
  unabhängig von der Blickrichtung), Zentrum im Lichtraum auf Texel gerastet → kein Flimmern beim Bewegen
  (Test `texel_snapping_is_stable_under_small_camera_moves`), Box zur Sonne hin um 400 m verlängert (Caster außerhalb
  des Bildes). Empfänger: Normal-Offset (0,6…2 Texel je nach N·L) + ½ Texel Tiefen-Bias + Slope-Bias der Pipeline,
  4 Vergleichs-Taps (je 2×2 bilinear), Ausblenden auf den letzten 10 % der Distanz.
- **Caster:** `castsShadows="true"` oder Schatten-Proxy; LOD/`clipDistance` wie im Bild (Hauptkamera); deckend
  (nur Tiefe), Alpha-Test (gleiche Maske wie im Bild, z. B. Laub `mMaskMap`), Impostor (Ebene zur Sonne gedreht,
  Silhouette aus dem Atlas); überblendete Materialien werfen keinen Schatten; Caster < ¾ Texel Radius entfallen je
  Kaskade. Culling pro Kaskade im Lichtraum, ein Durchlauf über alle Instanzen. Foliage optional (nur Kaskade 0/1,
  ohne Billboards). Ohne Backface-Culling. Haupt- und Schatten-Culling in *einem* Durchlauf über die Instanzen.
  Zeichnen per `multi_draw_indexed_indirect` (mit `INDIRECT_FIRST_INSTANCE`), Alpha-Caster mit nur einem
  Texturzugriff eine Mip gröber (`shadow_alpha`).
- **Caching:** Die Shadow Map wird nur neu gezeichnet, wenn sich Kamera, Einstellungen, Instanzen, Materialien/
  Texturen ändern (mit Foliage-Schatten jedes Frame). Env `BETTEREDITOR_SHADOW_ALWAYS=1` erzwingt jedes Frame
  (Benchmark „Kamera in Bewegung“).
- **Empfänger:** Terrain, Meshes mit `receiveShadows="true"`, projizierte Decals, Foliage. Impostoren empfangen nicht
  (Ebene zeigt im Bild zur Kamera, im Shadow-Pass zur Sonne → Selbstschatten-Artefakte). Terrain wirft (noch) keinen
  Schatten.
- Menü Ansicht → Schatten: an/aus, Qualität (Auflösung/Distanz), Distanz-Regler, Foliage; gespeichert in der Config.

## Abfragen von Terrain und Szene (Übersetzung)
- **Terrain** im Pixel-Shader: Normale, Farbe, Rauheit, Porosität und Höhe unter einer Position relativ zur Kamera. `buildingShader`
  blendet so in `terrainSampleVT` und `customParallax_terrainSampleVT` am Boden über. Ohne Terrain und im Schattenpass liegt der Boden
  unendlich tief.
- **Brechung** bei `<Refractionmap>` auf durchsichtigen Materialien: Szene hinter der Fläche, um Normale × `bumpScale` verschoben, mal
  `coeff` und dem nicht gespiegelten Anteil. Die Kopie der Szene enthält nur Deckendes. Andere durchsichtige Flächen dahinter
  erscheinen deshalb unverzerrt.

## Offen
- Jahreszeiten (Auswahl im Editor), `seasonalTintIntensity` je Baum, Blüten (`SEASONAL_FLOWERS`), Wind.
- Impostor: Parallaxe/Pixeltiefe aus `billboardDepth`, Dithering-Übergang LOD0↔LOD1.
- Weitere Familien: `treeTrunkShader` (`customParallax`), `billboardShader`, `buildingShader` (Masken/Schmutz/Moos).
