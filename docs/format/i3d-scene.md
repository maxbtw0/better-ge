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
  bekommen `max(nodeId)+1`. [H] Ob GE beim Speichern neu nummeriert, ist offen.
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
- **LOD [H]:** `TransformGroup lodDistance="d0 d1 …"` – Kind *i* (Scene-Node-Reihenfolge) ist aktiv, wenn der Abstand
  Kamera → Weltposition der LOD-Gruppe in `[d_i, d_{i+1})` liegt (letztes Kind bis ∞); gilt für den ganzen Teilbaum
  des Kindes. mapUS: 21.300 LOD-Gruppen, meist `"0 15"`/`"0 25"` mit LOD0/LOD1.
- **clipDistance [GE, T6]:** Objekt wird nicht gezeichnet, wenn Abstand Kamera → Bounding-Sphere-Oberfläche >
  `clipDistance`. **Nicht vererbt:** Der Wert einer TransformGroup wirkt im GE-Viewport nicht auf die Kinder (T6: Gruppe 50,
  Kind ohne Wert = Standard 1000000, Kind mit 500 → beide nach ihrem eigenen Wert). GE zeigt ohne Attribut 1000000 an.
  (mapUS: 54.975 Shapes ohne eigene clipDistance, aber mit Vorfahr mit einer – im Spiel evtl. anders, [H].)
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
| Custom Shader | `customShaderId` → `<File>` (Shader-XML), `customShaderVariation`, Kinder `<CustomParameter name value>`, `<Custommap name fileId>` | [V] (noch nicht dargestellt) |

- `cosPower`, `specularColor` als echte Spekularfarbe u. ä. kommen in FS25-i3ds nicht vor.
- Kinder-Reihenfolge [V]: die Standard-Slots stehen immer in der Folge `Reflectionmap/Refractionmap, Texture, Normalmap,
  Glossmap, Emissivemap`; `CustomParameter`/`Custommap` stehen davor (GE 10, häufigster Fall) oder dahinter.
  `Command::SetMaterialTexture` fügt neue Slots entsprechend ein, neue `<File>` mit `fileId = max+1` ans Ende von `<Files>`.
- Ohne `specularColor` und Gloss Map [H]: Editor nimmt Glätte 0,25, Verdeckung 1, Metall 0 (GE-Wert unbekannt → GE-Test T7).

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
- Mit UV v = Zeilenrichtung (Texturen werden zeilenweise wie in der Datei hochgeladen; Silo-Textur erscheint richtig)
  folgt: Störnormale = R·T − G·B + Z·N mit B = dP/dv. Umschaltbar unter Ansicht → „Normal Maps als DirectX (Y−) lesen“.
  Im Screenshot-Vergleich am Silo kein deutlicher Unterschied erkennbar → Bestätigung im GE offen (T7).

### Alpha [H]
- `alphaBlending="true"` → Alpha-Blending mit Diffuse-Alpha (Fenster, Glas, Decals).
- Diffuse-Textur mit genutztem Alpha (Werte < 0,5) **ohne** `alphaBlending` → Alpha-Test bei 0,5. mapUS: 69 Materialien
  (alle BC7), durchweg Zäune/Netze/Gitter/Laub/Decals (`fence13Transparent`, `chainFence`, `autumnLeafs`, `cage01net`…);
  die BC1-Diffuse-Maps haben nie Punch-Through-Alpha.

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
