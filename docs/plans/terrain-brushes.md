# Terrain-Pinsel (Fenster „Terrain Brushes“)

Stand 2026-12-14. Fenster → Map → **Terrain Brushes** bzw. die Pinsel-Knöpfe der Werkzeugleiste (Terrain formen, Bodentextur,
Foliage, Info-Layer). Angelehnt an das GE-Fenster „Terrain Bearbeitung“; es geht um das Arbeitsgefühl, nicht um eine
1:1-Kopie. Die prozedurale Platzierung hat ein eigenes Fenster (`crates/app/src/panels/procedural.rs`).

## Bedienung
- **Einfärbung:** Info-Layer, Masken (Prozedural, nur bei aktivem Pinsel) und Farmlands (Field Toolkit) färben das ganze
  Terrain im Shader ein, aus einem Farbindex je Texel und 256 Farben (`crates/app/src/plane_overlay.rs`).
- **Reiter:** Höhe, Textur, Foliage, Info, Prozedural. Ein Werkzeugleisten-Knopf öffnet das Fenster mit seinem Reiter und schaltet
  den Malmodus ein; ein zweiter Klick schaltet ihn aus. Im Fenster: Schalter „Pinsel aktiv“. Schließen des Fensters beendet
  den Malmodus. Ohne Malmodus wählt ein Klick im Viewport wie gewohnt aus.
- **Maustasten:** LMT/MMT/RMT haben je eine Operation (GE-Standard: Hinzufügen / Glätten bzw. – / Entfernen). Bei gedrückter
  **Alt**-Taste gehören alle Tasten der Kamera; die Operation „Kamera“ lässt eine Taste dauerhaft navigieren.
- **Strg+Mausrad** ändert die Pinselgröße, **Strg+R** übernimmt den Wert unter dem Pinsel (Tastenkürzel einstellbar):
  Höhe → „Ersetzen“-Höhe, Textur → Layer (bevorzugt sein CombinedLayer), Foliage → FoliageType **mit Wachstumszustand**,
  Info → Wert.
- **Ein Strich = ein Undo-Schritt** (`MapDocument::begin_stroke`/`end_stroke`), Speichern mit Strg+S.
- **Abschnitt „Pinsel“** ist in allen Reitern gleich und teilt sich Größe, Härte und Pinselart (Vorgabe des Nutzers,
  2026-12-15). Nur die Höhe hat zusätzlich die Deckkraft je Maustaste und eigene Tastenbelegungen; Textur, Foliage, Info
  und Prozedural malen immer mit voller Deckkraft und teilen sich Tasten und Rauschen.
- **Voreinstellungen** gelten in allen Reitern: Größe/Härte/Art immer, Tasten/Deckkraft/Rauschen nur in derselben Art von
  Reiter (Höhe bzw. Malen). Gespeichert in `config.ron`.
- **Info:** Gruppe und Wertnamen kommen wie im GE aus der i3d (farmlands → „Lands“ → „Farmland 1“ …); ohne Auswahl gilt die
  erste Gruppe. Wert per Auswahlfeld oder Zahl. Der gewählte Layer wird sofort geladen und um den Pinsel bzw. die Bildmitte
  eingefärbt, aus der Ferne mit gröberen Zellen.

## Operationen (`scene::brush`)
| Reiter | Operationen | Daten |
|---|---|---|
| Höhe | Hinzufügen, Entfernen, Glätten, Ersetzen (Zielhöhe, Limit nur anheben/absenken), Erodieren (Tropfen) | Heightmap (`heightMapId`, 16 bit) |
| Textur | Hinzufügen, Entfernen; Limit-To: Neigung, nur auf Textur, nur bei Foliage (+ Zustand) | Weight-Maps (je `<Layer>`) |
| Foliage | Hinzufügen (Typ + Zustand), Entfernen (wählbar: alles im MultiLayer = Standard, nur dieser Typ, nur Typ + Zustand); Limit-To wie Textur | FoliageMultiLayer-GDM |
| Info | Hinzufügen (Wert in Gruppe/Kanälen), Entfernen (nur dieser Wert oder jeder) | InfoLayer-GRLE |
| Prozedural | Hinzufügen/Entfernen, frei oder auf eine Maske. Was platziert wird, legt das Fenster „Prozedurale Platzierung“ fest | Szenengraph, Density Maps, Weights, Masken |

Stärke je Abdruck = Deckkraft · Falloff (Härte, Rund/Quadratisch) · Rauschen (fBm: Saat, Beständigkeit, Frequenz in 1/m,
Oktaven; optional nur auf Hinzufügen/Ersetzen), skaliert mit der Zeit seit dem letzten Abdruck. Eigene Festlegungen [H]:
Anheben = Deckkraft · Radius · 1 m/s, Glätten/Ersetzen/Dichte `1 − (1 − a)^(dt · 10)`, Glätten = Box-Filter (Radius ≈ 10 %
des Pinsels). Textur „Hinzufügen“ setzt den Texel exklusiv auf einen Layer (die Basegame-Weights sind eine geditherte
Index-Karte, `docs/format/terrain.md`); bei CombinedLayern wählt ein Rauschmuster (Flecken von einigen Metern) die Variante
01/02. Foliage/Info: Stärken unter 1 (weicher Rand) dithern (ein Teil der Texel).

## Technik
- Heightmap und gepackte Weights hängen im Dokument (`scene::terrain_edit`): die App übergibt sie nach dem Laden
  (`attach_heightmap`, `attach_terrain_weights`). Striche sichern je berührter 64²-Kachel einmal den Vorher-Zustand
  (Heightmap, Weights, Data Planes) und erzeugen beim Abschluss Deltas nur für geänderte Kacheln.
- `ChangeSet::heights_changed`/`weights_changed` → Renderer: GPU-Teilupload, **Teilupdate der LOD-Pyramide** (Min/Max und
  Höhenfehler je 64er-Block, identisch zum Neuaufbau, Test `update_rect_matches_full_rebuild`), betroffene Foliage-Zellen
  neu, CPU-Kopie für Raycasts. Nach dem Strich: terrainDecals neu projizieren, Fern-Farbkarte neu bauen.
- Speichern: Heightmap als 16-bit-Grau-PNG; Weight-Maps: Original lesen, nur das geänderte Rechteck je Layer aus den gepackten
  Weights ersetzen (Texel mit mehr als vier Layern bleiben außerhalb exakt). Schreibschutz (`$data`) wird vor dem
  Schreiben geprüft.
- mapUS (Release): Abdruck Höhe r = 20 m 0,02 ms, Glätten 0,04 ms, Textur/Foliage r = 10 m 0,03 ms; LOD-Teilupdate ≈ 1 ms.

## Offen
- GE-Test T13 laut Nutzer ohne Probleme; offen ist der Pixelvergleich nach einem GE-Speichern (`docs/ge-tests.md`).
- Anzeige „Verarbeitete Höhe“, Foliage-Kanal-Checkboxen wie im GE.
- Raten und Erosionsparameter gegen das GE-Gefühl abstimmen (Nutzer-Feedback).
