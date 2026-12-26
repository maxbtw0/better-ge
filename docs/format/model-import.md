# Modell-Import: glTF/GLB, FBX, OBJ

Crate `crates/model_import`. Aufruf über Datei → Importieren…, Ziehen ins Fenster oder `ge.importModel(…)`.
glTF liest ein eigener Leser, FBX und OBJ/MTL die C-Bibliothek `ufbx`. Tests: `crates/model_import/tests/import.rs`
mit Modellen aus Blender 5.0 (`make_fixtures.py`). Im GIANTS Editor ist das Ergebnis noch nicht geprüft.

| Inhalt | glTF/GLB | FBX | OBJ | In der i3d |
|---|---|---|---|---|
| Dreiecke, Normalen, UV 1–4 | ja | ja | UV 1 | Shape, Tangenten neu berechnet. Ohne Normalen: geglättet bis 45° |
| Vertexfarben | ja | ja | ja | im Mesh, sichtbar nur mit passendem Shader |
| Hierarchie, Instanzen | ja | ja | – | Nodes, gleiche Meshes teilen sich eine `shapeId` |
| Einheit, Achsen | Meter, Y oben | aus der Datei | Dialog | Meter, Y oben |
| Material | PBR, Specular-Glossiness | PBR, Phong | MTL | `diffuseColor`, `specularColor`, `alphaBlending` |
| Texturen | PNG, JPG, WebP, eingebettet | auch eingebettet | ja | DDS mit Mipmaps in `assets/<Modell>/` |
| LOD-Gruppen | – | ja | – | `lodDistance` |
| Custom Properties | `extras` | ja | – | Benutzerattribute |
| Lichter, Kameras | ja | ja | – | wahlweise, ohne Helligkeit |

Nicht übernommen, mit Meldung: Skinning (Mesh kommt in der Pose der Datei), Animationen, Morph Targets, Kurven, NURBS.
Draco- und Meshopt-Kompression sowie KTX2-Texturen werden nicht gelesen.

## Umrechnung
- **UV:** glTF zählt v von oben, die i3d von unten (v' = 1 − v). FBX und OBJ passen schon. `KHR_texture_transform` und
  der UV-Satz der Grundfarbe werden in UV 1 eingerechnet. Texturen auf anderen UVs entfallen mit Meldung.
- **Gloss Map:** R = 1 − Rauheit, G = Verdeckung, B = Metall (Belegung siehe `i3d-scene.md`).
- **Format:** Normal Maps und Farbe mit Alpha als BC7, alles andere als BC1. Kanten auf die nächste Zweierpotenz.
- **Skalierung:** Der Faktor aus dem Dialog, Einheitenreste (0,01, 100, 0,0254 …) und Spiegelungen stecken in der
  Geometrie, die Nodes behalten positive Skalierung. Ungleichmäßige Skalierung bleibt am Node.
- **Materialien:** Gleicher Name und gleiche Eigenschaften wie ein vorhandenes: Es wird mitbenutzt.
- **Dateien:** Vorhandene Texturen werden nie überschrieben. Netzwerkpfade aus Modelldateien werden nicht geöffnet.
