# Plan: Transform-Gizmo

Stand 2026-12-09. Status: **umgesetzt** (`crates/app/src/gizmo.rs`, Einbindung `panels/viewport.rs`, Befehl
`Command::SetTransforms`), GE-Vergleich durch den Nutzer offen. Danach: Merged Mesh → Skinned Mesh.

Umsetzungsdetails:
- Symbolleiste oben rechts im Viewport (Modus, Objekt/Welt, Raster-Magnet) + Ansicht → Gizmo (Schrittweiten).
  Alles in der Config gespeichert. Hilfe → Steuerung listet die Kürzel.
- Raster: Magnet-Schalter **oder** Strg beim Ziehen (kehrt den Schalter um). Standard 0,5 m · 15° · ×0,1.
- Werteanzeige am Mauszeiger („X +1,250 m“, „37,5°“, „× 1,200“).
- Skalieren ändert immer die lokale `scale` jedes Nodes (auch in Welt-Ausrichtung), Positionen bei Mehrfachauswahl
  bleiben (kein Skalieren um den Pivot).
- Unveränderte Komponenten behalten ihren exakten Text in der i3d (Rundungsrauschen wird verworfen).
- Strg+Z während des Ziehens beendet das Ziehen (sonst je Frame ein Undo-Schritt).
- mapUS: größte Gruppe `locations` (121.492 Nodes) ziehen = 0,84 ms/Frame im Dokumentmodell (`map_us_gizmo_drag_largest_group_per_frame`).

## Vorgaben des Nutzers (GE-Verhalten)
- Gizmo ist bei Auswahl **immer sichtbar**, 4 Modi: **Alles** (Verschieben + Drehen + Skalieren), Verschieben, Drehen, Skalieren.
- Tastenkürzel wie **Maya**: W = Verschieben, E = Drehen, R = Skalieren; Q = Alles (Maya: Q = Auswahl – bei uns gibt
  es keinen gizmolosen Modus, daher Q für den kombinierten Gizmo; leicht änderbar).
  Kein Konflikt mit der Kamera: WASD/QE fliegen nur bei gehaltener rechter Maustaste (`camera.rs`, GIANTS-Schema).
- Orientierung: Standard **Objekt (lokal)**, umschaltbar auf Welt. Menü dafür gibt es noch nicht → Eintrag in
  Ansicht-Menü/Symbolleiste + Config.
- **Snapping** gewünscht (Schrittweiten einstellbar, z. B. Strg gehalten oder Toggle).
- **Mehrfachauswahl** wird transformiert (wie GE).
- Türkiser Mittelpunkt = **nur gleichmäßiges Skalieren**.

## Gizmo-Elemente (aus GE-Screenshots)
| Element | Funktion |
|---|---|
| Pfeile X rot / Y grün / Z blau | Verschieben auf Achse |
| Würfel an den Achsenenden | Skalieren auf Achse |
| Farbige Quadrate zwischen zwei Achsen | Verschieben in Ebene (Farbe = Normalenachse, rot = YZ) |
| Türkiser Mittelpunkt | gleichmäßig skalieren |
| Ringe rot/grün/blau | Drehen um X/Y/Z (nur vordere Hälfte gezeichnet) |
| Weißer Außenring | Drehen um die Blickachse |
| Gelb | Hover/aktiv; beim Drehen gelber Winkelsektor (Start-/aktueller Winkel) |
Gizmo sitzt am Pivot (nicht Mesh-Mitte), konstante Bildschirmgröße.

## Umsetzung
1. **`app/src/gizmo.rs` – Mathematik, UI-frei testbar**
   - Achse: nächster Punkt Mausstrahl ↔ Achsenlinie; Ebene: Strahl ∩ Ebene.
   - Drehen: Strahl ∩ Ringebene, Winkel per atan2; bei streifender Ebene Fallback auf Bildschirm-Tangente.
   - Skalieren: Faktor aus Mausweg relativ zur Gizmogröße, immer lokale Achsen.
   - Rückrechnung: `lokal_neu = parent_welt⁻¹ · delta · welt_start` → `Transform::from_matrix`.
   - Euler-Stabilität: unter äquivalenten Lösungen die zu den Startwinkeln nächste wählen, ±360° abrollen
     (sonst springt `0 180 0` → `180 0 180`). Reihenfolge Rz·Ry·Rx ist GE-bestätigt (T5).
   - Snapping: auf Delta (Verschieben in m, Drehen in °, Skalieren in Faktor-Schritten).
2. **Hit-Test** in Bildschirmpixeln gegen projizierte Elemente, Tiefe entscheidet; Vorrang vor Objekt-Picking,
   Klick auf Gizmo ändert die Auswahl nicht.
3. **Zeichnen** zunächst mit egui-Painter (projiziert, immer obenauf, eigene Tiefensortierung) → keine Änderung am
   `render`-Crate. Hover gelb, Drehsektor, optional Werte-Label beim Ziehen.
4. **Viewport-Integration**: Drücken → `begin_transaction("Transformieren")`, pro Frame `SetTransform`,
   Loslassen → `commit_transaction`, **Esc/Rechtsklick** → `cancel_transaction`.
   Mehrfachauswahl: Nodes überspringen, deren Vorfahr ebenfalls ausgewählt ist. Pivot: Primärauswahl (wie Attribute).
   Modus/Orientierung/Snapping in Config.
5. **Tests**: Mathe (auch mit gedrehtem/skaliertem Parent, Euler-Kontinuität), Hit-Test-Priorität, egui-Drag-Test
   (Node bewegt sich, genau ein Undo-Schritt, Abbruch = byte-identisch), Performance (Gruppe mit vielen Kindern ziehen).

## Offen
- Pivot bei Mehrfachauswahl: Primärauswahl (zuletzt gewählt) angenommen – GE-Verhalten prüfen (ggf. Auswahlmitte).
- Skalieren einer Mehrfachauswahl um den Pivot (Positionen mitskalieren)? GE-Verhalten prüfen.
- Gizmo zeichnet immer obenauf (egui-Painter); eigener wgpu-Pass nur bei Bedarf.
