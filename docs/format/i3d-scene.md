# .i3d – Scene-Semantik (Scenegraph, Transforms, Kamera)

Code: `crates/scene` (Dokumentmodell). **[V]** = an mapUS/Roundtrip verifiziert · **[H]** = Hypothese (GE-Test offen).

## Scene-Nodes [V]
- Alle Elemente unter `<Scene>` mit `nodeId` sind Scene-Nodes; in mapUS hat **jeder** Node-Tag ein `nodeId`
  (Shape 87.328, TransformGroup 57.826, ReferenceNode 16.465, Light 2.026, Note 77, NavigationMesh 4,
  TerrainTransformGroup 1, Camera 1 = 163.728 Nodes).
- Elemente ohne `nodeId` unter Scene sind Node-Daten, keine Nodes: Terrain-Kinder `OccluderLods`, `Layers`,
  `FoliageSystem`, `InfoLayer`, `DetailLayer`, `ProceduralPlacementMasks`, … Regel im Code: Node = Tag aus
  `NODE_TAGS` (TransformGroup, Shape, Light, Camera, ReferenceNode, TerrainTransformGroup, NavigationMesh, Dummy, Note,
  AudioSource, Particle, Spline) **oder** hat `nodeId`; Nicht-Nodes werden samt Teilbaum übersprungen.
- `nodeId`-Werte sind eindeutig, aber nicht in Dokumentreihenfolge fortlaufend (mapUS 25181…260950); neue Nodes
  bekommen `max(nodeId)+1`. [GE T12] Der GE nummeriert neu: `nodeId` 10–15 geladen, als 15–20 gespeichert.
- `<Shape shapeId>` → Entity der `.i3d.shapes` (`<Shapes externalShapesFile>`, relativ zur i3d): alle 87.328
  Shape-Nodes auflösbar, davon 86.053 auf Meshes und 1.275 auf Splines; 4 `NavigationMesh shapeId` → NavMesh-Entities.
- `materialIds` ist komma-separiert (`"136,137"`), [H] ein Eintrag pro Mesh-Subset in Subset-Reihenfolge. Alle
  `materialIds` sichtbarer Shapes lösen auf `<Material materialId>` auf.
- `ReferenceNode referenceId` → `<File fileId>`; `Material customShaderId` → `<File fileId>` (Shader-XML) [H].
- Sichtbar + renderbar (`visibility` nicht false inkl. Vorfahren, `nonRenderable` nicht true): 58.744 von 87.328 Shapes.

## Transforms
- `translation` (Default 0 0 0), `rotation` in **Grad** (Default 0 0 0), `scale` (Default 1 1 1), `visibility`
  (Default true). Fehlende Attribute = Default [V: GE lässt Defaults weg, z. B. Shapes ohne translation].
- **Rotationsreihenfolge [GE, T5]:** Euler XYZ, X zuerst (extrinsisch), d. h. für Spaltenvektoren `R = Rz·Ry·Rx`,
  lokale Matrix `M = T·R·S`, Welt = Eltern-Welt · lokal. Stütze: Blender-Exporter (i3dio) und
  Blender-Importer verwenden beide `Euler('XYZ')` = genau diese Konvention. Im GE bestätigt (T5, `rotation="90 90 0"` → lokale +Y zeigt nach Welt +X).
- `visibility="false"` vererbt sich auf alle Kinder [GE, T5].
- **Zahlenformat [V]:** GE schreibt Transform-Werte wie `printf("%g")` mit 6 signifikanten Stellen
  (`-491.341`, `1.28564e-06`, `35`). `scene::math::fmt_g` reproduziert alle 387.210 translation/rotation/scale-
  Komponenten von mapUS byte-identisch aus dem geparsten f32.
- Editor-Verhalten beim Schreiben: nur geänderte Komponenten werden neu formatiert, fehlende Attribute mit
  Default-Wert bleiben weg [H: entspricht GE].

## Kamera `persp` [V]
`<Camera name="persp" translation rotation visibility="false" nodeId fov="60" nearClip="0.01" farClip="6000"
orthographicHeight="1500"/>`, direktes Kind von `<Scene>` (mapUS: zweites Kind nach `sun`). GE aktualisiert beim
Speichern translation/rotation mit der Editor-Kamera (T2–T4). Der Editor tut dasselbe über
`SaveOptions { persp }` bzw. `set_persp_camera` (kein Undo-Schritt, setzt kein „geändert“).
[H] Kamera blickt entlang lokal −Z (GIANTS/OpenGL-Konvention) – für die Übernahme in die Editor-Kamera zu prüfen.

## Darstellung im Viewport (Implementierung `crates/app/src/render_sync.rs`)
- `<Shape>` + `shapeId` → Mesh-Entity; ein Draw-Bereich pro **Subset**, Material = `materialIds[i]` (Texturen + GGX, siehe „Materialien“; ohne Diffuse Map `diffuseColor`
  bzw. grau). Subset-Indizes sind **absolut** (bezogen auf das ganze Mesh) [H: in mapUS hat nur
  1 Subset firstVertex > 0, dessen Indizes liegen in firstVertex..firstVertex+numVertices; Code fällt sonst auf relativ zurück].
- `nonRenderable="true"` wird nicht gezeichnet; unsichtbare Nodes (inkl. vererbter Sichtbarkeit) werden gecullt.
- **Backface-Culling [GE, Nutzer; Windung V]:** GE zeichnet Shapes **einseitig**, außer `doubleSided="true"`
  (Form-Tab „Doppelseitig“; mapUS 137×, Basegame 7.876×, nur der Wert `true` kommt vor → Standard false).
  Windung [V, Test `render_sync::tests::map_us_winding_convention`]: über alle 3.004 mapUS-Meshes mit Normalen
  (1,33 Mio. Dreiecke) zeigt die Geometrienormale cross(b − a, c − a) zu **99,90 %** der Fläche in Richtung der
  Vertex-Normalen (3.002 Meshes überwiegend) → **CCW = Vorderseite**. Projektion ohne Y-Flip, Reverse-Z ändert nur
  die Tiefe → wgpu `FrontFace::Ccw`, `cull_mode: Back`. Spiegelnde Weltmatrix (Determinante < 0, ungerade Zahl
  negativer Skalierungen) dreht die Windung um → eigene Pipeline mit `FrontFace::Cw` [H: GE-Verhalten bei
  Spiegelung ungetestet; mapUS hat keinen Node mit ungerader Zahl negativer Skalierungen].
  Doppelseitige Shapes: Pipeline ohne Culling, Rückseiten mit umgedrehter Normale beleuchtet (`front_facing`).
  Umsetzung: 3 Material-Pässe × 4 Cull-Varianten (einseitig/doppelseitig × gespiegelt) = 12 Pipelines, Draw-Listen
  pro Variante (`render::CullVariant`, `draw_list_index`); `doubleSided` ändern = Instanz-Update ohne Neuaufbau.
- **terrainDecal [GE, Nutzer]:** projiziert das Mesh auf das Terrain. Zusammen mit „Nicht darstellbar“
  (`nonRenderable`) wird das ursprüngliche Mesh nicht angezeigt, die Projektion aufs Terrain aber schon; ohne
  `nonRenderable` sind Original **und** Projektion zu sehen.
  mapUS: 1.368 Shapes `terrainDecal="true" renderedInViewports="false" castsShadows="false"` (ohne nonRenderable),
  2 mit nonRenderable; 2 weitere `renderedInViewports="false"` ohne terrainDecal. Dazu terrainDecals in
  Referenzdateien, v. a. `infrastucture.i3d` (181: **Straßen** `mainRoad*`, `townRoad*`, `gravelRoad`, …) und
  `decalsInfrastucture.i3d` (109 `autumnDecal`).
  - **Mesh-Geometrie liegt nicht auf dem Terrain [V, Messung]** (`terrain_decals::tests::map_us_decal_clearance_probe`,
    3,8 Mio. Abtastpunkte auf den Dreiecken der 1.370 mapUS-Decals gegen die volle Heightmap): 40,9 % > 1 cm *unter*
    dem Terrain, 38,7 % > 5 cm, Minimum −7,6 m, p1 −3,8 m, p95 +2,0 m (Decals sind ebene Flächen, oft gedreht/
    schwebend). Als normales Mesh gezeichnet „buggen“ sie in den Boden (Nutzer-Bug). Terrain-LOD spielt dafür kaum
    eine Rolle (Stride 1 → 16: 40,9 → 42,5 %).
  - **Editor: Projektion** (`crates/render/src/decal.rs`, `decal_gpu.rs`, `shaders/decal.wgsl`,
    `crates/app/src/terrain_decals.rs`): Dreiecke senkrecht aufs Terrain projiziert, in x/z an der Terrain-
    Triangulierung zerschnitten (Linien x = k, z = k, x + z = k); der Vertex-Shader berechnet die Höhe aus derselben
    Heightmap und der LOD-Stufe des Chunks an dieser Stelle (LOD-Karte je 64-Texel-Block) → exakt auf der gezeichneten
    Oberfläche, jede LOD-Stufe. Test `map_us_terrain_decals_lie_on_rendered_terrain`: 4,7 Mio. Vertices, alle ≤ 5 mm
    (f32-Rundung an Steilhängen; vorher 3,4 Mio. von 3,8 Mio. Punkten daneben, max. 12,4 m). Zeichnen direkt nach dem
    Terrain: Alpha-Blending, kein Tiefenschreiben, Tiefen-Bias (konstant 8, Steigung 2), ohne Culling.
    mapUS: 1.370 Decals → 1,56 Mio. Dreiecke (Messung vor Vertex Paint). Vertexformat mit Vertexfarben: 28 Byte.
  - **Reihenfolge im GE [V, GE 10.0.14, T29]:** Es zeichnet das Mesh, das an der Stelle **höher liegt**, auch über größerem
    `decalLayer` (Linie 0,04 m/Ebene 12 lag über Dreck 0,02 m/Ebene 15). Gleich hohe Lagen flimmern, auch innerhalb eines
    Meshes. Abstände ab 0,04 m genügen, mehrere Meter Höhe schaden nicht: Zu sehen ist nur die Projektion.
  - Reihenfolge in Better GE [weicht ab]: `decalLayer` aufsteigend, innerhalb einer Ebene nach mittlerer Höhe der Mesh-Vertices über dem
    Terrain (gestapelte Teile wie Fahrbahnmarkierung über Fahrbahn bleiben oben).
  - Alpha: Standard-Decals blenden mit Textur-Alpha × begrenztem Vertex-Alpha [H]. Für `vertexPaintShader`
    wertet der Projektionspass `alphaMap` und `ALPHA_GRADIENT` aus und erhält Vertex-Alpha über 1
    (siehe `shaders.md`). UV wie Meshes (1 − v), siehe `i3d-shapes.md`.
  - **`renderedInViewports="false"` [H]:** Mesh im Viewport nicht zeichnen, nur die Projektion. Umschaltbar unter
    Ansicht → „terrainDecal: nur Projektion bei renderedInViewports=false“ (Standard an). nonRenderable-Decals zeigen
    immer nur die Projektion (behalten dafür einen Slot, Mesh ausgeblendet). Ohne Terrain: keine Projektion, Mesh wie
    bisher. Test `render_sync::tests::terrain_decal_shapes_follow_non_renderable`. GE-Bestätigung offen.
  - Schatten-Proxys (`renderedInViewports="false"` + `castsShadows="true"`, z. B. `proxyMesh` der Bäume) werden
    ausgeblendet [H, siehe `shaders.md`]; terrainDecals sind davon ausgenommen.
- **UserAttributes [GE, T20]:** GE 10.0.14 speichert Attributwerte **unmaskiert**. Enthält ein Wert `"`, ist die
  gespeicherte i3d kein gültiges XML mehr. Eigene Werte daher ohne `"` (und vorsorglich ohne `&`, `<`, `>`) schreiben.
  `i3dxml::Document::from_bytes` maskiert solche `<Attribute>`-Zeilen beim Laden nach.
- **LOD [H]:** `TransformGroup lodDistance="d0 d1 …"` – Kind *i* (Scene-Node-Reihenfolge) ist aktiv, wenn der Abstand
  Kamera → Weltposition der LOD-Gruppe in `[d_i, d_{i+1})` liegt (letztes Kind bis ∞); gilt für den ganzen Teilbaum
  des Kindes. mapUS: 21.300 LOD-Gruppen, meist `"0 15"`/`"0 25"` mit LOD0/LOD1.
- **clipDistance [GE, T6]:** Objekt wird nicht gezeichnet, wenn Abstand Kamera → Bounding-Sphere-Oberfläche >
  `clipDistance`. **Nicht vererbt:** Der Wert einer TransformGroup wirkt im GE-Viewport nicht auf die Kinder (T6: Gruppe 50,
  Kind ohne Wert = Standard 1000000, Kind mit 500 → beide nach ihrem eigenen Wert). GE zeigt ohne Attribut 1000000 an.
  (mapUS: 54.975 Shapes ohne eigene clipDistance, aber mit Vorfahr mit einer – im Spiel evtl. anders, [H].)
- **ReferenceNode [H, Implementierung `crates/app/src/references.rs`]:** `referenceId` → `<File>` → externe i3d mit
  eigener `.i3d.shapes`, eigenen `<Files>`/`<Materials>` (Pfade relativ zur Referenzdatei bzw. `$data`). Inhalt =
  alle Root-Nodes der `<Scene>` der Datei, Weltmatrix = ReferenceNode · Matrix in der Datei; Sichtbarkeit,
  nonRenderable, clipDistance, LOD und doubleSided wie in der Hauptmap, aber aus der Datei (ein Attribut am
  ReferenceNode wirkt nicht auf den Inhalt). mapUS: 16.465 ReferenceNodes auf 467 Dateien (+ 6 nur verschachtelt
  referenzierte = 473), alle ladbar; Attribute am ReferenceNode nur name/translation/rotation/scale/referenceId/nodeId.
  Editor: jede Datei einmal laden (Worker-Pool, Fortschritt in der Statusleiste, Map zuerst ohne Referenzen),
  rekursiv mit Zyklusschutz; gleiche (Datei, shapeId) teilen ein Mesh; Slots gehören dem ReferenceNode (Picking und
  Auswahl wählen ihn, Transform/Sichtbarkeit wirken live). Referenzdateien werden nie geschrieben.
  Scenegraph: ReferenceNode mit Link-Icon; der Inhalt wird **nicht** als Unterbaum gezeigt, sondern im
  Attribute-Panel (Datei, Pfad, Ladezustand, Nodes/Meshes/Instanzen) – Begründung: der Scenegraph spiegelt das
  Dokument (163.728 Zeilen in mapUS) und alle Befehle arbeiten auf ihm; ein ausgegrauter Fremd-Unterbaum bräuchte
  ein zweites, nicht editierbares Node-Modell in Scenegraph/Suche/Auswahl. Später möglich, wenn GE-Verhalten geklärt.
- **Baum-Shader / Billboard-Impostor:** siehe `shaders.md` – LOD0-Laub (`treeBranchShader`) schneidet über `mMaskMap`
  (R + G) aus [V], LOD1 (`billboardSemiOctahedronShader`) wählt die Kachel des 8×8-Atlas aus der Blickrichtung
  (Halbkugel-Oktaeder, drei Kacheln überblendet, Rasterzeile 0 unten im Bild [V]).
- Kamera `persp` → Editor-Kamera: Blickrichtung = `R · (0, 0, −1)`; Rückweg R = Ry(yaw)·Rx(pitch), kein Roll
  [V: Roundtrip-Test mit den mapUS-Werten; GE-Blickrichtung selbst noch [H]].

## Materialien (Standardfelder des GE-Material-Editors)
Code: `scene::Material` (`crates/scene/src/tables.rs`), Renderer-Abbildung `crates/app/src/textures.rs`.
Datenbasis: mapUS (662 Materialien) + alle 5.079 Basegame-i3ds (39.072 Materialien).

| GE-Feld | i3d | Status |
|---|---|---|
| Name | `Material name` | [V] |
| Diffuse Map | Kind `<Texture fileId>` | [V] |
| Diffuse Color (R G B [A]) | `Material diffuseColor="r g b a"` | [V] Kommt **genau dann** vor, wenn kein `<Texture>` existiert (Basegame: 2.957 mit Farbe/ohne Map, 36.041 mit Map/ohne Farbe, nie beides). Häufigster Wert `0.5 0.5 0.5 1`. [H] linear interpretiert. |
| Gloss Map | Kind `<Glossmap fileId>` (Datei `*_specular`) | [V] |
| Glätte / Metalligkeit | `Material specularColor="R G B"` | [V] Kommt **genau dann** vor, wenn keine `<Glossmap>` existiert (1.601 vs. 34.807, nie beides). [H] Kanäle wie die Gloss Map: R = Glätte, G = Verdeckung (GE schreibt in mapUS immer 1, z. B. `0.501961 1 0.501961`, `0.8 1 0`), B = Metalligkeit. Ältere Dateien: `0.5 0.5 0.5`, `0 0 0`. |
| Normal Map | Kind `<Normalmap fileId>` | [V] |
| Bump Tiefe | `<Normalmap bumpDepth="…">` | [V] Attribut am Normalmap-Kind (469×, Werte 0.2–1.5, nie `1` → [H] Standard 1 wird weggelassen) |
| Emissive Map | Kind `<Emissivemap fileId>` | [V] (25× im Basegame, mapUS: keine) |
| Emissive Farbe | `Material emissiveColor="r g b a"` | [V] (2×, `lightBeams.i3d`) |
| Alpha Blending | `Material alphaBlending="true"` | [V] (4.658× `true`, 1× `false`) |
| Refl. | Kind `<Reflectionmap type="planar" refractiveIndex bumpScale>` | [H] (141×); `<Refractionmap coeff bumpScale type withSSRData>` (178×) |
| Shading Rate | `Material shadingRate="2x2"` | [V] Werte `2x1`, `2x2`, `2x4`, `4x4` (48×); [H] `1x1` = Attribut fehlt |
| Custom Shader | `customShaderId` → `<File>` (Shader-XML), `customShaderVariation`, Kinder `<CustomParameter name value>`, `<Custommap name fileId>` | [V] Auflösung gegen die Shader-XML und Darstellung: `shaders.md` |

- `cosPower`, `specularColor` als echte Spekularfarbe u. ä. kommen in FS25-i3ds nicht vor.
- Kinder-Reihenfolge [V]: die Standard-Slots stehen immer in der Folge `Reflectionmap/Refractionmap, Texture, Normalmap,
  Glossmap, Emissivemap`; `CustomParameter`/`Custommap` stehen davor (GE 10, häufigster Fall) oder dahinter.
  `Command::SetMaterialTexture` fügt neue Slots entsprechend ein, neue `<File>` mit `fileId = max+1` ans Ende von `<Files>`.
- Ohne `specularColor` und Gloss Map [H]: Editor nimmt Glätte 0,25, Verdeckung 1, Metall 0 (GE-Wert unbekannt → GE-Test T7).

### Bearbeiten pro Objekt, geteilter Editor, Zusammenfassen (`scene/src/material_edit.rs`)
- Wie im GE gehört das Material im Material-Tab dem **ausgewählten Objekt**: verweisen auch andere Elemente darauf
  (`materialIds` der Shapes, `materialId` an Terrain/DetailLayer/…), bekommt das Objekt vor der ersten Änderung eine
  Kopie (gleicher Name, `materialId = max + 1`, direkt hinter dem Original; gleicher Undo-Schritt, Logzeile).
- **Geteilter Editor** (Umschalter im Tab): Änderung am Material selbst, Slot-Name für alle Subsets mit dem Material.
  Der Name wird immer direkt am Material geändert.
- Nach jeder Änderung: hat das Material jetzt dieselben Eigenschaften wie ein anderes (Name und materialId egal,
  Zahlen normalisiert, `fileId`/`customShaderId` über den Dateipfad, Kinder ohne Reihenfolge), fragt Better GE
  „zusammenfassen?“; Ja stellt alle Verweise um, löscht das Duplikat (eigener Undo-Schritt) und schreibt eine
  Logzeile. GE fragt ebenso [Nutzerangabe]; genaue GE-Vergleichsregeln [H].

### Shape Instance Material Parameters (`<PerInstanceMaterialParameters>`)
Shader-Parameter mit `perShapeInstance="true"` (z. B. `yOffset`, `hideSectionStates` im placeableShader) lassen sich je
Shape überschreiben. Struktur in mapUS (960 Einträge) und den Basegame-Placeables [V]:

```xml
  </Materials>


  <PerInstanceMaterialParameters>
    <PerInstanceMaterialParameter nodeId="25181">
      <CustomParameter materialIndex="0" name="yOffset" value="-0.00832367 "/>
    </PerInstanceMaterialParameter>
  </PerInstanceMaterialParameters>


  <Shapes ...>
```

- `nodeId` = `nodeId` der Shape, `materialIndex` = Index in deren `materialIds`; Einträge aufsteigend nach `nodeId` [V].
- `value`: jede Komponente gefolgt von einem Leerzeichen. Bei `float` verifiziert (3130 Werte im Basegame, alle `float`), bei
  mehreren Komponenten `"x y z w "` [H].
- Abschnitt nur vorhanden, wenn es Einträge gibt [V: 3 von 208 Basegame-i3ds]. Der Editor entfernt leere Einträge/Abschnitte.
- Ohne Instanzwert gilt der Material-Parameter (`<CustomParameter>` bzw. Default der Shader-XML) [H].
- Offen [H]: Was GE beim Löschen/Kopieren einer Shape mit Instanzwerten macht (der Editor lässt Einträge bisher stehen).

### Texturdateien [V]
- mapUS referenziert 1.193 Texturdateien, **alle** als `.png` (eine als `.PNG`); auf der Platte liegt jeweils die
  gleichnamige `.dds` (keine einzige `.png`). Auflösung im Editor: erst `<Stamm>.dds`, dann der exakte Pfad.
- Formate in mapUS: BC1/DXT1 (Diffuse 331, Normal 351, Gloss 377) und BC7 (DX10, DXGI 98: Diffuse 83, Normal 39, Gloss 12),
  immer mit voller Mip-Kette; 1,1 GB auf der Platte, Kantenlängen 8–8192 (79× 4096, 2× 8192).
- Normal Maps sind 3-Kanal (BC1/BC7, B = z), nicht BC5.

### Kanalbelegung `_specular` (Gloss Map) [H, an 281 mapUS-Texturen plausibilisiert]
R = Glätte (Mittel 0,1–0,6), G = Umgebungsverdeckung (meist hell 0,8–1, dunkle Fugen), B = Metalligkeit (meist 0, bei
Metallteilen bimodal 0/1, z. B. `oilLamp`, `publicLighSet`, `watchtower`). Passt zu `specularColor` mit G = 1.

### Normal-Map-Konvention [H, stark gestützt]
- Mesh-Tangenten (Option 0x080, f32[4]) [V]: an allen 2.138 mapUS-Meshes mit Tangenten gilt flächengewichtet zu 100 %
  `xyz` ∥ dP/du und `w · (N × T)` ∥ dP/dv (UV0 wie gespeichert); Test `render_sync::tests::map_us_tangent_convention`.
- Normal Maps: Integrabilitätstest (∂R/∂Zeile vs. ∂G/∂Spalte) an 72 mapUS-Normal-Maps: 63 eindeutig
  „Grün = +∂h/∂Zeile“ (OpenGL/Y+, Zeile 0 oben), 9 ohne klare Aussage (Laub/Gitter) → **OpenGL-Konvention**.
- UV-Konvention [V, 2026-12-09]: V der `.i3d.shapes` zeigt **nach oben** (v = 0 = unterste Bildzeile), siehe
  `i3d-shapes.md` „UV-Konvention“. Für die GPU gilt v' = 1 − v (Zeile 0 oben) und das Tangenten-Vorzeichen w wird
  mitgedreht, sodass im Shader weiterhin B = w·(N × T) = dP/dv' = Richtung wachsender Bildzeile gilt (wie der
  Fallback über Bildschirm-Ableitungen). Test `render_sync::tests::map_us_gpu_tangent_frame_matches_gpu_uv`.
- Damit: Störnormale = R·T − G·B + Z·N mit B = dP/dv' (Grün = „im Bild nach oben“ = OpenGL/Y+).
  Umschaltbar unter Ansicht → „Normal Maps als DirectX (Y−) lesen“. Bis 2026-12-09 lag V ungespiegelt auf der GPU
  (falscher Atlas-Ausschnitt, gespiegelte Schrift); die Normal-Map-Formel bezog sich auf dieselbe Sampling-Richtung
  und bleibt unverändert. Bestätigung im GE offen (T7).

### Alpha [H]
- `alphaBlending="true"` → Alpha-Blending mit Diffuse-Alpha (Fenster, Glas, Decals).
- Diffuse-Textur mit genutztem Alpha (Werte < 0,5) **ohne** `alphaBlending` → Alpha-Test bei 0,5. mapUS: 69 Materialien
  (alle BC7), durchweg Zäune/Netze/Gitter/Laub/Decals (`fence13Transparent`, `chainFence`, `autumnLeafs`, `cage01net`…);
  die BC1-Diffuse-Maps haben nie Punch-Through-Alpha.

## Attribute-Panel (GE-Tabs) – Zuordnung GE-Feld → XML
Code: `scene::attributes` (Feldtabelle, Defaults, Kombination, Index-Pfad, Rigid Body, UserAttributes),
UI `crates/app/src/panels/attributes.rs`, Tests `crates/scene/tests/attributes.rs`.
Quellen: mapUS, 5.079 Basegame-i3ds, Attributnamen-Strings in GE 10.0.14 `editor.exe` (Writer-Block
`lockedgroup … debugMarkerType debugMarkerColor minClipDistance objectMask … buildNavMeshMask doubleSided
materialHolder terrainDecal renderedInViewports distanceBlending occluder`, Masken per `0x%x`, Bools `="true"/"false"`).

**Schreibregel [V an mapUS/Basegame]:** GE schreibt Booleans nur, wenn sie vom Standard abweichen (Flags nur
`true`; `distanceBlending`/`renderedInViewports`/`collision` nur `false`). Ausnahme: `castsShadows` und
`receiveShadows` stehen an **jedem** Shape (beide Werte). Masken stehen hex (`0x3e`), vereinzelt dezimal (`254`,
`64`) → Editor liest beides, schreibt `0x%x`. Standardwert im Panel → Attribut wird entfernt.

| Tab | GE-Feld | XML | Standard | Status |
|---|---|---|---|---|
| Transform | Name / ID | `name` / `nodeId` | – | [V] |
| Transform | Index Pfad | – (berechnet) `r>i\|j\|k`: r = Index des obersten Vorfahren unter `<Scene>`, dann Kind-Indizes (nur Scene-Nodes) | – | [H] Format aus GE-Screenshot |
| Transform | Gesperrte Gruppe | `lockedgroup` | false | [V] |
| Transform | Verschieben/Rotation/Skalierung | `translation`/`rotation`/`scale` | 0/0/1 | [V] |
| Transform | Sichtbarkeit | `visibility` | true | [V] |
| Transform | Clipdistanz | `clipDistance` | 1000000 | [V] (GE-Anzeige T6) |
| Transform | Min Clip Distanz | `minClipDistance` | 0 | Name [V: editor.exe], kommt in keiner Datei vor, Standard [H] |
| Transform | Objekt Maske (Hex) | `objectMask` | 0 | Name [V], Standard = Anzeige bei neuem Würfel, wird dann nicht geschrieben [GE T12] (Werte: `0xff007f`, `0x8000`, `0xff03ff`, Light `0x83ff0000`) |
| Transform | Marker Typ / Marker Farbe | `debugMarkerType` / `debugMarkerColor` | – | Name [V: editor.exe], Werteformat [H] (nie in Dateien) |
| Transform | LOD | `lodDistance` (+ `lodBlending="false"`) | – | [V] |
| Transform | Rigid Body (Checkbox) | an = `static`/`dynamic`/`kinematic`=`true` **oder** `compoundChild`=`true`; an setzt `static` | aus | [V] Namen; „an setzt `static`“ [GE T12] |
| Transform | Joint | `joint` (+ `breakableJoint`, `jointBreakForce`, `rotMin/Max*`, `transMin/Max*`) | false | [V]; Detailfelder nur unter „XML (roh)“ |
| Transform | Kombinierte Werte: Clipdistanz | Minimum über Node + Vorfahren (fehlend = 1000000) | – | [H] passt zum GE-Beispiel (eigene 1000000, Parent 110 → 110); Viewport wendet es nicht an (T6) |
| Transform | Kombinierte Werte: Min Clip Distanz | Maximum über Node + Vorfahren | – | [H] |
| Transform | Kombinierte Werte: Objekt Maske | UND aller gesetzten `objectMask` auf dem Pfad | – | [H] |
| Form | Geometrie | Entity-Name aus `.i3d.shapes` (`shapeId`) | – | [V] |
| Form | Spline Typ / Geschlossen | Entity-Typ 2 (kubisch) / 6 (linear), `flags1` Bit 0 | – | [V] Format, Bezeichnung [H] |
| Form | Instanzen | Anzahl Shapes mit gleicher `shapeId` | – | [H] |
| Form | Skinning / Root Bone Id / Bones | `skinBindNodeIds` (vorhanden / erster Eintrag / Anzahl) | – | [H] Root Bone = erster Eintrag |
| Form | Cast Shadowmap | `castsShadows` | immer geschrieben | [V] |
| Form | Schattenwurf empfangen | `receiveShadows` | immer geschrieben | [V] |
| Form | Nicht darstellbar | `nonRenderable` | false | [V] |
| Form | Abstandsübergang | `distanceBlending` | true | [V] |
| Form | In Ansichtsfenstern gerendert | `renderedInViewports` | true | [V] |
| Form | Occluder Mesh | `occluder` | false | [V] |
| Form | Terrain-Decal | `terrainDecal` | false | [V] |
| Form | CPU Mesh | Options-Bit `0x01000000` der Mesh-Entity | – | [H] (nur Anzeige) |
| Form | Tangents | Options-Bit `0x080` | – | [V] (nur Anzeige) |
| Form | Doppelseitig | `doubleSided` | false | [V] |
| Form | Material Halter | `materialHolder` | false | [V] |
| Form | Build Nav Mesh Mask (Hex) | `buildNavMeshMask` | unbekannt | Name [V], Standard [H] (Werte `0xfe`, `254`, `0xe`) |
| Form | Decal Ebene | `decalLayer` | 0 | [H] Standard (Werte 1–21, nie 0) |
| Form | Materialien / Draw Calls | Anzahl `materialIds` / Anzahl Subsets | – | [H] |
| Form | BV Radius / center | Bounding-Sphere der Mesh-Entity | – | [V] |
| Form | Vertex Kompressionsbereich | `vtx_compression` der Mesh-Entity (`vertexCompressionRange`) | – | [H] |
| Licht | (statt „Form“ bei `<Light>`) Typ | `type` (`point`, `spot`, `directional`, `ambient`) | immer geschrieben | [V] Namen (mapUS, Basegame, `editor.exe`) |
| Licht | Diffuse / Specular | `emitDiffuse` / `emitSpecular` | immer geschrieben, true | [V] |
| Licht | Lichtstreuung / Intensität / Streukegel | `scattering` (nur `true` geschrieben) / `scatteringIntensity` / `scatteringConeAngle` | false / 1 / 0 | Namen [V], Standard [H] |
| Licht | Reichweite / Farbe R G B / Kegelwinkel / Abfallen | `range` / `color="r g b"` / `coneAngle` / `dropOff` | 500 / 1 1 1 / 60 / 5 | [V] (GE „Erstellen → Licht“, samples/lichter.i3d); `coneAngle`/`dropOff` schreibt GE nur bei Spots |
| Licht | IES Profil | `iesProfileFileId` (File-ID) | – | [V] Name |
| Licht | Cast Shadow Map | `castShadowMap` (nur `true` geschrieben) | false | [V] |
| Licht | Schattenkarte Bias / Slope Scale Bias / Slope Clamp | `depthMapBias` / `depthMapSlopeScaleBias` / `depthMapSlopeClamp` | 0.0012 / 2 / 0.0005 | [V] (GE zeigt 3 Nachkommastellen: 0.001) |
| Licht | Shadow Map Auflösung / Fernabstand / Extrusionsabstand | `depthMapResolution` / `shadowFarDistance` / `shadowExtrusionDistance` | 1024 / 1000 / 200 | [V] |
| Licht | Num Splits / Auto Split Distance Parameter | `numShadowMapSplits` / `shadowMapSplitDistancesParameter` (GE schreibt sie nur bei Richtungslichtern, dort 5 / 0.9) | 1 / 0.9 | [V] |
| Licht | Split Distance #1–#8 | `shadowMapSplitDistance%u` (`editor.exe`) | automatisch | [H] Index-Basis unbekannt, im Panel noch nicht editierbar |
| Licht | Final Cascade Fixed Bbox Min/Max | `lastShadowMapSplitBboxMin` / `…Max` (`"x,y,z"`, Komma!) | – | [V] |
| Licht | Weiche Schatten Licht Größe / Lichtabstand / Tiefenverzerrungsfaktor / max. Halbschatten | `softShadowsLightSize` / `softShadowsLightDistance` / `softShadowsDepthBiasFactor` / `softShadowsMaxPenumbraSize` | 0.5 (Spot 0.01) / 15 / 1 (Spot 5) / 0.5 | [V] |
| Licht | Dynamisch, Scattering Richtung X/Y/Z, Shadow Map Viewer | kein XML-Attribut gefunden | – | [H] nicht gespeichert, im Panel weggelassen |
| Sichtb. | Parent verwenden | kein Attribut: an = keines der Bedingungsattribute gesetzt | an | [H] (GE kennt „Vis. Cond. Use Parent“, schreibt aber kein eigenes Attribut) |
| Sichtb. | Minute des Tages (Start/Ende) | `minuteOfDayStart` / `minuteOfDayEnd` | nicht gesetzt | [V] |
| Sichtb. | Tag des Jahres (Start/Ende) | `dayOfYearStart` / `dayOfYearEnd` | nicht gesetzt | [V] |
| Sichtb. | Wetter benötigte / verhinderte Maske (Hex) | `weatherRequiredMask` / `weatherPreventMask` | nicht gesetzt | [V] (`0x0` kommt 36× vor → „nicht gesetzt“ ≠ 0 [H]) |
| Sichtb. | Viewer Spaciality Required/Prevent Mask (Hex) | `viewerSpacialityRequiredMask` / `viewerSpacialityPreventMask` | nicht gesetzt | [V] |
| Sichtb. | Unsichtbar darstellen | `renderInvisible` | false | [V] |
| Sichtb. | Sichtbare Shader Parameter | `visibleShaderParameter` | nicht gesetzt | [V] Name, Typ Zahl [H] (Werte 2, 5, 10, 20) |
| Benutzer | Benutzerattribute | `<UserAttributes><UserAttribute nodeId><Attribute name type value/>` | – | [V] Struktur; Typen `boolean`, `integer`, `float`, `string`, `scriptCallback` |

- UserAttributes [V an mapUS]: Container nach `<Scene>`/`<ProceduralPlacement>` am Dateiende, `UserAttribute` nach
  `nodeId` aufsteigend, `Attribute` alphabetisch nach `name` [H: Sortierung so beobachtet]. Editor fügt neue Einträge
  entsprechend ein und entfernt ein leeres `<UserAttribute>`.


### Tab „Rigid Body“ (GE 10.0.14, nur sichtbar bei Rigid Bodies)
Quellen: GE-Screenshots des Nutzers (2026-12-14), Basegame-Statistik (mapUS + 400 i3ds, 35.024 Rigid Bodies),
`editor.exe`-Writer-Block `solverIterationCount joint rollingFriction density linearDamping angularDamping
staticFriction dynamicFriction collision restitution compound compoundChild` + `trigger collisionFilterGroup
collisionFilterMask` (`collisionMask` = alter Einzelmasken-Name, wird beim Laden migriert: Wert in Gruppe **und** Maske,
`sdk/collisionMasks.txt`).

| GE-Feld | XML | Standard | Status |
|---|---|---|---|
| Rigid Body Type | `static` / `dynamic` / `kinematic` | Static | [V] |
| Verbindung | `compound` | false | [V]; nur mit dynamic/kinematic, bei static entfernt der GE das Flag [GE T12] |
| Verbindungskind | `compoundChild` | false | [V]; Kinder haben **nie** einen Typ-Flag (284/284, [GE T12]). Im GE-Tab sind Typ und Haken gesperrt, angezeigt wird „Static“. Unter einem statischen Compound entfernt der GE das Flag und schreibt `static="true"`. Typ vom Compound [H] |
| Kollision | `collision` | true | [V] (nur `false` geschrieben) |
| Auslöser | `trigger` | false | [V] |
| Voreinstellung | – (Gruppe+Maske = Preset aus `collisionMaskFlags.xml`) | – | [V] Presets |
| Kollisionsfiltergruppe (Hex) | `collisionFilterGroup` | `ff` | Anzeige [V Screenshot]; „fehlt = ff“ [GE T12]: fehlt an 48 % der Rigid Bodies, `0xff` nie explizit |
| Kollisionsfiltermaske (Hex) | `collisionFilterMask` | `ff` | dito; fehlt an 5,6 %, dann immer auch die Gruppe |
| Restitution | `restitution` | 0 | [V] |
| Statische Reibung / Gleitreibung | `staticFriction` / `dynamicFriction` | 0.5 / 0.5 | [V] (Basegame: 1.3) |
| Linear / Angular Damping | `linearDamping` / `angularDamping` | 0 / 0.01 | [V] / Name [V editor.exe] |
| Dichte | `density` | 1 | [V] (Basegame meist 0.0001) |
| Solver Iterations | `solverIterationCount` | 4 | Name [V editor.exe], nie in Dateien |
| Masse / Schwerpunkt | – (berechnet) | – | [GE T12] Dichte × Mesh-Volumen mit Skalierung (Würfel 2×1×1, Dichte 2 → 4); ein dynamischer Compound zählt seine Kinder mit (je mit eigener Dichte [H]) |
| – | `rollingFriction` | – | nur im Writer, nicht im Panel; bleibt unter „XML (roh)“ |

**Filter-Regel** (`sdk/collisionMasks.txt`): A und B kollidieren, wenn `A.group & B.mask` **und** `B.group & A.mask`;
Gruppe `0xffffffff` macht die Prüfung einseitig. Bit-Namen + Presets: `<GE>/shared/collisionMaskFlags.xml`; Better GE
lädt die Datei des neuesten installierten **Farming**-GE (≥ Hälfte der FS25-Bitnamen; GE 10.5.x ist Project Motor
Racing mit anderen Bits und wird übersprungen), sonst eingebaute Tabelle (= GE 10.0.14, Test `builtin_matches_ge_10_0_14_file`).

**„Warning: Mesh cooking '<Name>'“**: GE erzeugt beim Einschalten von Rigid Body (oder beim Laden ohne vorgekochte
Daten) die Physikdaten (`tm` Triangle-Mesh für static/kinematic, `cm` Convex Hull für dynamic) – reine Info, kein
Fehler (T2). Zusatz „(Scale: x,y,z)“, wenn die Kollision nicht Skalierung 1 hat.

### Tab „Höhenmanipulator“ (`<PPHeightManipulator>`, GE 10.0.14, T27) [V]
```xml
<PPHeightManipulator name="ppHeightManipulator" nodeId="12" fileId="2" type="0" mode="2" noiseSeed="1" noiseFrequency="0.25"
                     noisePersistence="0.6" noiseOctave="8" falloff="0" falloffEdge="0"/>
```
- `type`: 0 Stempel, 1 Rauschen, 2 Glätten. `mode`: 0 Minimum, 1 Maximum, 2 Ersetzen.
- Die Höhen-Map muss ein PNG mit **16-Bit-Graustufen** sein. Bei jedem anderen Bild meldet der GE „Format must be 16bpc GRAY“,
  lädt den Node nicht, und er fehlt nach dem Speichern.
- 1 Pixel = 1 m, Pixel `i` liegt bei `i − (Breite − 1) / 2` (ganzzahlig), Höhe = Wert / 256 (m, ganzzahlig), Wert 0 = Loch.
- Größe X/Z = Pixel · Skalierung. Der GE zeigt für Y nur die halbe Höhe, Better GE die tatsächliche.
- Wirkung aufs Terrain hat der Node im GE nur über dessen prozedurales Platzieren (`unprocessedHeightMapFileId`): Rauschen wirkte,
  Stempel und Spline-Oberflächen ohne messbare Wirkung, Glätten verschob das ganze Terrain um 2 Pixel. Better GE wendet
  ihn deshalb nicht an.

### Prozedurale Platzierung (GE 10.0.14, T28)
Code: `crates/scene/src/procedural/`.
- `<ProceduralPlacementMasks blockMaskFileId>` steht im Terrain nach `<Layers>`, je Maske `<Mask name fileId/>` [V mapUS].
  Masken sind 8-Bit-Graustufen-PNGs. Bits der Blockmaske: 1 Textur, 2 Foliage, 4 Mesh [H].
- `<ProceduralPlacement>` steht nach `<Scene>` [V]: `<Types>` (Mindestabstand je Typenpaar), `<Objects>`
  (`reference` mit `fileId`, `terrainFoliage` mit `foliageTypeName` und `channels` = Typindex | Zustand << Typbits),
  `<Rules>` in Ausführungsreihenfolge. Texturen nennt die Regel direkt über den Namen des (Combined)Layers.
- Der GE wählt je Texel ein Objekt der ganzen Regel. Ein Preset mit Bäumen, Foliage und Texturen wird deshalb zu bis zu
  drei `<Rule>`s (`…_Texture`, `…_Foliage`, `…_Trees`).
- Beim Speichern verwirft der GE unbekannte Attribute an `<Rule>`, behält aber zusätzliche `<Arg>` im `<Script>` [V T28].
  Dort stehen `betterGEGroup`, `betterGEDensity`, `betterGEPatch` und `betterGESeed`. Für das Lua-Skript sind sie
  unbenutzte Variablen, der GE platziert also immer mit voller Dichte.
- Eigene Python-Regeln: `betterGEPython` = Pfad relativ zur Map (`placementScripts/*.py`). `Script` bleibt
  `scatterInMask.lua`, damit der GE die Regel ohne Fehler lädt und erhält [V T28]; dort läuft die normale Verteilung.
- `scaleMin`/`scaleMax` lässt der GE bei Foliage und Texturen weg, `fileId`s nummeriert er neu [V T28].
- Platzierte i3ds: `<ReferenceNode>` in der TransformGroup `procGenGroup` [V mapAS, mapEU].

## Undo/Redo-Mechanik (Implementierung)
Jede Änderung speichert die Arena-Slots, die sie berührt (Element, Text-/Whitespace-Knoten des Elternelements,
Teilbaum), vor und nach der Änderung (`i3dxml::RawNode`). Undo/Redo schreiben diese Slots zurück → das Dokument ist
**byte-identisch** wiederhergestellt (getestet an mapUS und an nicht-kanonischer Formatierung mit CRLF/Single-Quotes),
NodeIds bleiben über Undo/Redo stabil.

## Vorgeschlagene GE-Tests
- ~~Rotationsreihenfolge~~ und ~~vererbte Sichtbarkeit~~: erledigt (T5).
- **Rotationsreihenfolge (erledigt):** TransformGroup mit `rotation="90 90 0"`, Kind-Shape (Würfel/Pfeil) bei `translation="0 1 0"`.
  Erwartung bei `Rz·Ry·Rx`: Kind liegt in Weltrichtung +X (bei umgekehrter Reihenfolge `Rx·Ry·Rz`: +Z).
- **Vererbte Sichtbarkeit:** Eltern-TG `visibility="false"`, Kind sichtbar → im GE unsichtbar?
- **nodeId bei neuen Nodes:** Map mit von uns erzeugtem Node (`max+1`) laden/speichern → nummeriert GE neu?
