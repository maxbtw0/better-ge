# Blender-Brücke (Better GE ⇄ Blender)

Stand: 2026-12-17. Code: `crates/bridge` (Rust), Add-on `crates/bridge/blender_addon/better_ge_bridge` (Python, in die
EXE eingebettet), App: `crates/app/src/blender_link.rs`. **[V]** = durch Test belegt, **[H]** = Hypothese.

## Ablauf
1. Datei → **In Blender öffnen** (ganze Szene) bzw. **Auswahl in Blender öffnen** (ausgewählte Teilbäume samt Kindern).
   Better GE schreibt ein Paket nach `%LOCALAPPDATA%/betterGE/blender/sessions/<sitzung>/` (die 3 neuesten bleiben), das
   Add-on nach `…/blender/addon/<hash>/` und startet die neueste Blender-Installation:
   `blender --python bootstrap.py -- --bge-package <ordner>`. Gesucht wird in Einstellungen → Blender (fester Pfad),
   Steam-Bibliotheken (`steamapps/libraryfolders.vdf`), `Program Files/Blender Foundation`,
   `%LOCALAPPDATA%/Programs/Blender Foundation`; die Version liefert `blender --version`.
2. Blender baut die Szene auf (Seitenleiste → **Better GE**: Attribute, Material, Senden).
3. **An Better GE senden** (Seitenleiste oder Datei-Menü) schreibt `return/<seq>/`. Better GE fragt jede Sekunde nach,
   vergleicht mit dem Stand beim Export und zeigt die Änderungsliste; **Übernehmen** = ein Undo-Schritt
   („Aus Blender übernehmen“). Wiederholtes Senden ist idempotent (immer gegen den Exportstand verglichen).

## Darstellung in Blender
- Wurzel-Empty `BetterGE` mit Rotation X +90° (GIANTS Y-oben → Blender Z-oben). Darunter liegen alle Werte im
  GIANTS-Raum: `location`/`rotation_euler` (XYZ, = i3d-Konvention)/`scale` sind die lokalen i3d-Werte.
- Shape mit Mesh → Mesh-Objekt, Shape mit Spline → Kurve (gleiche shapeId = gemeinsame Daten), Light → Licht, Camera →
  Kamera; TransformGroup, ReferenceNode, AudioSource, Note, NavigationMesh, Dynamic, Terrain, … → Empty.
  Proxys (`… (Proxy)`, gesperrt): Eltern der ausgewählten Wurzeln und Bones außerhalb der Auswahl, an ihrer Weltlage;
  werden nicht zurückgeschrieben, dürfen aber Eltern neuer/umgehängter Objekte sein.
- Mesh: GIANTS-Vertices mit gleicher Position, gleichem Skin und gleichem Generic-Wert werden verschweißt; jede Ecke
  trägt ihren GIANTS-Vertex im Corner-Attribut `bge_vid` (Index + 1). Normalen als Custom Normals (Blender 5.3
  speichert sie pro Ecke exakt [V]), UVs `UV0…UV3`, Farben `Color` (FLOAT_COLOR, Ecke), Generic `bge_generic`.
  Material-Slots = Subsets in Reihenfolge. Dreiecke mit doppeltem Index werden nicht exportiert und bleiben erhalten.
- Skin: Vertex-Gruppen je Bone (Name = Node-Name, Zuordnung zur uid in `bge_bones`). Merged Meshes werden mit
  `Shape⁻¹ · Bone` in den Shape-Raum gerechnet. **Armature-Vorschau**: versteckte Armature `<name>_bones` (Kind des
  Meshes, Bones in Bind-Pose), jeder Bone folgt per *Copy Transforms* seinem Empty → Empty bewegen verformt das Mesh
  [V: Kabine +1 m → Vertex +1,0 m]. Bones mit Skalierung ≠ 1 folgen nicht.
- Attribute als Custom Properties `ge_<name>` (typisiert nach `scene::attributes::FIELDS`; Hex-Masken als Text,
  unbekannte Attribute: `true/false` → bool, sonst Text). Materialien: `ge_shader`, `ge_variation`, `ge_p_<param>`
  (Zahlenliste), `ge_t_<slot>` (Texture/Normalmap/…), `ge_m_<custommap>`, `ge_a_<attribut>`, `ge_slot`
  (Material-Slot-Name, s. u.). Viewport-Näherung:
  Principled BSDF mit Diffuse-/Normal-DDS bzw. `colorScale`/`diffuseColor`.
- Identität: `bge_uid` an Objekten (`n<arena>`), Meshes (`s<shapeId>`), Materialien (`m<materialId>`); neue Objekte
  bekommen `b<zufall>`. Duplikate (Strg+D kopiert Properties) erkennt das Add-on am Blender-Namen (`bge_bl_name`) und
  vergibt neue uids. Originalnamen (auch doppelte GIANTS-Namen, > 63 Zeichen) stehen in `bge_name`.

- Normalen, die Blender nicht darstellen kann (entartete Dreiecke, Normale gegen die Fläche; kommt im Basegame vor),
  stehen als zurückgelesener Wert im Corner-Attribut `bge_nrm`: unverändert zurückgelesen = Original-Normale.
- **Benutzerattribute** als `geu_<name>`, Typen in `bge_user_types`.

### Lichter und Kameras (`native.py`)
Diese Attribute gibt es nur als echte Blender-Eigenschaft (keine `ge_`-Property). `bge_native` am Objekt merkt sich je
Attribut den GIANTS-Wert und den Blender-Wert nach dem Setzen. Blender-Wert unverändert → GIANTS-Wert unverändert (auch
außerhalb der Blender-Grenzen, z. B. `fov="180"`), sonst Umrechnung. Eine von Hand angelegte `ge_`-Property hat Vorrang.

| GIANTS | Blender |
|---|---|
| `type` point / spot / directional / ambient | Point / Spot / Sun / Point (Area → spot, 120°) |
| `color` | Farbe; die Leistung skaliert sie: Faktor = Leistung / Leistung beim Export |
| `range` | Custom Distance; neue Lichter ohne Custom Distance: √(Leistung / 2,5) (1000 W → 20 m) |
| `coneAngle` | Spot Size (voller Winkel) |
| `castShadowMap`, `emitDiffuse`, `emitSpecular` | Shadow, Diffuse-/Specular-Faktor > 0 |
| `dropOff` | bleibt `ge_dropOff`; Spot Blend = dropOff / 5 (begrenzt auf 1), dort geändert → dropOff = 5 · Blend |
| `fov` (vertikal) | Sichtfeld, Sensor-Einpassung „Vertical“ |
| `nearClip`, `farClip`, `orthographicHeight` | Clip Start, Clip End, Orthographic Scale |

GIANTS-Lichter haben keine Leistung; die angezeigte (2,5 · range² W) ist nur eine Viewport-Näherung [H]. Neue Lichter
bekommen die übrigen Attribute wie „Erstellen → Licht“, Schattenattribute nur mit Schatten.

### Splines (`curves.py`)
Die Kurvenpunkte sind genau die CVs: kubisch = NURBS (Ordnung 4), linear = Poly, geschlossen = Cyclic. Offene kubische
GIANTS-Splines kann eine NURBS mit denselben Punkten nicht zeigen; der Geometry-Nodes-Modifier „Better GE Spline“ rechnet
die CVs in die gleichwertige Bézierkurve um (Punkt = EP, Griffe = (2·P + Nachbar)/3). Er wird nicht übertragen
[V: ausgewertete Kurve < 1 cm neben der GIANTS-Kurve, Blender 3.6/4.2/5.0/5.3]. Für neue NURBS: Seitenleiste → „Verlauf wie im
GIANTS Editor“. **Bézierkurven** werden umgerechnet (`scene::spline::fit_bezier`): gerade Abschnitte → linear, sonst kubisch
durch die Bézierpunkte, je Abschnitt so oft unterteilt (≤ 32×), bis die Abweichung ≤ 5 mm ist. Nur die erste Spline einer
Kurve zählt (Warnung). Neue Kurven mit Bevel/Extrude, Text, Flächen und Metaballs kommen als Mesh an.

## Paketformat (Version 2)
`manifest.json` ([`bridge::package::Manifest`]): Nodes (Proxys zuerst, dann Vorordnung), Meshes, alle Materialien der Map
(`used` = von exportierten Shapes benutzt), alle Shader aus `$data/shaders` + von Materialien benutzte (Parameter,
Texturen, Variationen mit Gruppen), Attribut-Schema. Je Mesh eine Binärdatei mit Little-Endian-Puffern, beschrieben durch
`sections` (`name`, `dtype` f32/i32, `comps`, `count`, `offset`):
`verts` (f32×3), `vert_bones`/`vert_weights` (i32×4/f32×4, Index in `bones`), `corner_vert`, `corner_vid`, `tri_subset`,
`corner_normal`, `corner_uv0…3`, `corner_color`, `corner_generic`.
Rückpaket `return/<seq>/manifest.json` ([`ReturnManifest`]): Objekte (uid, Eltern-uid, lokale Matrix + TRS, `ge_`-Attribute,
Mesh-uid, Material-uid je Slot), Meshes (Ecken aus `loop_triangles`: `verts`, `corner_vert`, `corner_vid`, `tri_slot`,
`corner_normal`, `corner_uv*`, `corner_color`, `corner_generic`, Gewichte `vg_count`/`vg_group`/`vg_weight`), Materialien.
Dazu `curves` (hin: `kind` cubic/linear, `closed`, `points`; zurück auch `bezier` mit `left`/`right`), `user_attrs`, `sources`
(Vorlagen einer Kopie), `corner_normal_same` und `warnings` (was das Add-on nicht übertragen konnte).
Zuletzt wird `done` geschrieben.

## Abgleich (`bridge::merge`, `bridge::apply`)
- **Unverändert = leerer Plan** [V: über 700 zufällige Basegame-i3ds (Fahrzeuge, Placeables, Maps-Teile), alle 894
  `trafficSplines` von mapUS, mit Blender 5.3 und 4.2, dazu Stichprobe von 24 i3ds und `trafficSplines` mit 3.6; `cargo run --release -p bridge --example blender_sweep -- <i3d> …`].
  NaN-UVs sowie zu kurze oder zu lange `materialIds` (beides im Basegame) bleiben erhalten.
- **Kopien** (Umschalt+D, Alt+D): `bge_src` nennt die Vorlage. Die Kopie behält Typ, den Text unveränderter Attribute,
  Benutzerattribute, Instanz-Parameter, shapeId (Navigationsmesh, Shapes ohne Geometrie in Blender) und
  `skinBindNodeIds`; mitkopierte Bones ersetzen die der Vorlage. Ein unverändert kopiertes Mesh nutzt dieselbe shapeId; wird es
  geändert, bekommt es eine eigene und behält alles Übrige der Vorlage (Skin-Art, Baumdaten, Tangenten, Slot-Namen).
  Kopierte Splines bekommen immer eine eigene shapeId. Ein Terrain lässt sich nicht kopieren.
- **Rückgängig in Blender**: `Session::applied` merkt sich übernommene Felder; sie werden auch dann verglichen, wenn Blender
  wieder den Exportstand schickt.
- Neue UV-Sätze (lückenlos ab UV0), Vertexfarben und Generic bestehender Meshes werden ergänzt; nur Ecken mit
  abweichenden Werten am selben Vertex (UV-Nähte) werden abgespalten.
- Namen und Texte außerhalb von Latin-1 werden mit Warnung durch `_` ersetzt (i3d/Shapes wären sonst nicht speicherbar).
- **Meshes** [V: Vario 700 über echtes Blender 5.3 ohne Änderung → leerer Plan]: Ein Dreieck bleibt in seinem Subset
  (Originalreihenfolge), wenn seine Ecken ein Original-Dreieck bilden und es das Material seines Slots hat. Ecken, die zum
  Original passen (Position 1e-4 relativ, Normale cos ≥ 0,9999, UV 1e-5, Farbe 1e-4, Gewicht 2e-3), übernehmen den
  Original-Vertex bitgenau. Weichen alle Ecken eines Vertex gleich ab (verschoben, neue Gewichte), wird er an Ort und Stelle
  geändert (Merged Mesh: zurück in den Bone-Raum [V]); sonst werden die abweichenden Dreiecke abgespalten. Übrige
  Dreiecke kommen je Material in **neue Subsets am Ende** mit eigenen Vertices (Kopien, wo sie zum Original passen).
  Leere Subsets entfallen. Tangenten nur für geänderte Vertices (dP/du, w aus dP/dv), Bounding Sphere nur bei geänderten
  Positionen (AABB-Mitte, größter Abstand [H]), Kollisions-Attachments entfallen bei geänderter Geometrie (GE kocht nach,
  T2). UV-Dichte neuer Subsets: die des Quell-Subsets, sonst √(UV-Fläche/Weltfläche) [H].
  Entartete Original-Normalen (≈ 0) kann Blender nicht darstellen; sie gelten als unverändert.
- Slot-Material in Blender getauscht → nur der `materialIds`-Eintrag ändert sich. `materialIds` aller Nodes mit dem Shape
  folgen den Subsets (andere Instanzen behalten ihre Einträge, neue Subsets bekommen das Blender-Material).
- **Material-Slot-Namen** (je Subset in der `.i3d.shapes`, v ≥ 9; Fahrzeug-XMLs: `materialSlotName`): Export als
  `slot_name` des Materials = häufigster nicht leerer Name der Subsets mit diesem Material in der Map (Basegame-Scan:
  297 Shapes-Dateien mit Slot-Namen, kein Material mit zwei verschiedenen Namen). In Blender `ge_slot` am Material
  (Seitenleiste → Material → Slot-Name). Geändert → alle Subsets der **übertragenen** Meshes mit diesem Material
  bekommen den neuen Namen (leer = entfernt); unverändert → Subsets behalten ihren Namen. Neue Subsets/Meshes bekommen
  den `ge_slot` ihres Materials [V: `vario.rs`, `blender_edits_vario`].
- Neue Vertex-Gruppen auf Bones → Bone wird an `skinBindNodeIds` angehängt.
- **Nodes**: Name, Eltern (MoveNode, Transform danach lokal zum neuen Eltern), Transformation (Vergleich als Matrix,
  unveränderte Komponenten behalten ihren Text), Attribute (Schema: `field_command`, d. h. GE-Formatierung, Standardwert
  entfernt das Attribut), Mesh-/Spline-Zuordnung, Benutzerattribute. Neue Objekte → `TransformGroup`/`Shape`/`Light`/`Camera`
  (neue Meshes: ein Subset je Slot,
  `castsShadows`/`receiveShadows` = true). Gelöschte Objekte → Löschen (im Dialog abwählbar, nur oberste).
  Entfernte Custom Properties entfernen das Attribut.
- **Materialien**: Name, Shader, Variation, Parameter (Vergleich als Zahlen), Texturen/Custommaps (absolute Pfade →
  `$data/…` bzw. relativ), Attribute. Neue Materialien bekommen `materialId = max + 1`; leere Slots das Standardmaterial
  `lambert1`. Konflikte (Wert auch in Better GE geändert) werden markiert und überschrieben.
- **Zusammenfassen** (Add-on, Seitenleiste → Better GE → „Identische Materialien zusammenfassen“, Standard aus,
  `merge_materials` im Rückpaket): neue Materialien, die einem vorhandenen gleichen (Name egal, Zahlen und
  Dateipfade normalisiert, `MapDocument::identical_material`), werden im selben Undo-Schritt mit diesem
  zusammengefasst; Logzeile je Material. Aus, damit Blender-Materialien ohne GIANTS-Eigenschaften (alle gleich grau)
  nicht zu einem einzigen verschmelzen [V: `vario.rs`].
- Anwenden in einer Transaktion; hat sich die Map seit dem Vergleich geändert, wird neu verglichen.

## Tests
`cargo test -p bridge` (Vario-Tests brauchen `samples/vario700`), mit echtem Blender: `cargo test -p bridge -- --ignored`
(`blender_roundtrip_vario`: leerer Plan + 4 Faces; `blender_edits_vario`: Vertex, Attribut, Umbenennen, Umhängen, Löschen,
neues Objekt, Gewichte, Undo byte-identisch). [V: GE-Test T11, 2026-12-14] Der GE lädt das zusätzliche Material
`T11_hoodGreen` und zeigt den Farbwechsel auf der Motorhaube an (siehe `docs/ge-tests.md`).

Ohne Blender: `tests/objects.rs` (alle Typen, Kopien, Rückgängig, UV-Sätze); mit Blender: `tests/blender_objects.rs`
(anderes Blender: Umgebungsvariable `BGE_BLENDER`).

## Offen
- Modifier und Shape Keys werden nicht angewendet (gesendet wird das Basis-Mesh, mit Warnung).
- Navigationsmeshes, Terrain und Partikel (`Dynamic`) sind Empties: Lage und Attribute bearbeitbar, Geometrie nicht.
- Ein in Blender gelöschter UV-Satz oder Farbkanal wird nicht entfernt.
- Neue Lichter/Kameras/Splines aus Blender noch nicht im GIANTS Editor geöffnet [H].
- Bind-Pose neuer gewichteter Meshes = aktuelle Lage der Bones.
