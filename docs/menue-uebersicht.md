# Better GE: Menüs und Fenster

Stand 25.12.2026, aus dem Quellcode gelesen (nicht am laufenden Programm durchgeklickt).
`▸` = Untermenü, `…` = öffnet einen Dialog.

## Menüleiste

### Datei
- Neu
- Öffnen…
- Erneut laden
- Speichern
- Speichern unter…
- *Trenner*
- Mod öffnen…
- Neuer Mod aus Spielinhalt…
- *Trenner*
- Importieren…
- Importieren als Referenz…
- Auswahl exportieren ▸ I3D…, OBJ…, FBX…
- Auswahl mit Dateien exportieren…
- *Trenner*
- In Blender öffnen
- Auswahl in Blender öffnen
- *Trenner*
- Zuletzt verwendete Dateien ▸ (Dateiliste), Liste leeren

### Bearbeiten
- Rückgängig
- Wiederholen
- *Trenner*
- Duplizieren
- Kopieren
- Einfügen
- *Trenner*
- Kamera aus aktueller Ansicht erstellen
- Attribute übertragen…
- Ersetzen…
- Löschen
- Umbenennen
- Auswahl fokussieren
- An Klickposition setzen
- *Trenner*
- Einstellungen…

### Einfügen
- Transform Group
- Kamera
- Audioquelle
- Spline
- Licht ▸ Punktlicht, Spotlicht, Richtungslicht
- Spline Oberfläche
- Navigations Mesh…
- Note
- PP Höhenmanipulator…
- Geometrische Körper ▸ Würfel, Ebene, Kugel, Zylinder, Kegel, Pyramide

### Ansicht
Jedes (Unter-)Menü hat unten „Menü abtrennen“.

- Kamera ▸ (Kameras der Map), Kamera aus aktueller Ansicht erstellen, Kamera zurücksetzen
- Framed Rotate, Egoperspektive, Pixel-Lupenmodus
- Wireframe / Schattiert
- Anzeigen ▸
  - Lichter, Audio Quelle, Physik
  - Physikalische Auswahl ▸ Alle aktivieren/deaktivieren, Frames, Aabbs, Massenmittelpunkt,
    Kollisionsgeometrie (Statisch, Dynamisch, Kinematisch, Trigger), Tiefentest deaktivieren
  - Form BVs, Kameras, Bones, Navigation Meshes, Dynamik (grau), Ausgewählt, Occluders (grau), Foliage
  - Spline-Kontrollpunkte, Spline Edit Points, Notizen, Terrain Drahtgitter, Terrain-Decals
- Auswählbar ▸ Lichter, Audio Quelle, Kameras, Splines, Spline-Kontrollpunkte, Spline Edit Points,
  Terrains, Meshes, Notizen, Nicht darstellbar, Einzelne Gewichtsknoten, Terrain-Decals
- Gitter, Polyanzahl, TAA aktivieren (grau)
- Profil ▸ Qualitätsprofile
- Debug ▸ Standard
  - Material ▸ 20 Ansichten (Albedo, Normals, Smoothness, Metalness, AO, Vertex Color …)
  - Beleuchtung ▸ Diffuse, Specular, Indirect, Light Grid, Shadow Splits, Shadow Casters
  - Leistung ▸ Triangle Density, Shading Rate, Mesh LOD, Mip Levels, Overdraw (3×), Draw-Calls (2×)
  - Misc ▸ Depth, Motion Vectors, Terrain Slopes
- Weiche Schatten umschalten

### Skripte
- Standardskripte ▸
  - Splines ▸ Align Spline to Collision, Fence and Power Line, Paint by Spline, Parallel Spline,
    Place Objects along Spline, River from Spline, Simplify Spline, Terrain Height by Spline
  - Array Tool, Clip Distances, Export i3d Mapping, Place Objects on Terrain, Random Rotation, Rename Numbered
- Nutzerskripte ▸ (eigene `.py`, Ordner werden Untermenüs)
- Skriptumgebung neu laden
- Nutzerskript-Ordner öffnen

### Fenster
- Viewport, Scenegraph, Attributes, Material, Materialliste, Mesh-Viewer, Asset Browser, Animation,
  Mod-Daten, Icons, Log, Python-Konsole
- Map ▸ Field Toolkit, Road Toolkit, Terrain Brushes, Prozedurale Platzierung, Ground Textures,
  Foliage Layers, Umgebung, Map-Prüfung, Placeables der Map
- Fahrzeug ▸ Config-Preview
- Gebäude ▸ Placeable Toolkit, Placeables der Map
- Workspace: Map, Fahrzeug, eigene Layouts (Rechtsklick → Löschen)
- Aktuelles Layout speichern unter…, Layout zurücksetzen, Alle OS-Fenster andocken

### Hilfe
- Steuerung
- Konfigurationsdatei anzeigen
- Log-Datei anzeigen
- Über Better GE

## Außerhalb der Menüleiste

**Werkzeugleiste (Standard):** Neue Map, Öffnen, Speichern, Speichern unter · Rückgängig, Wiederholen ·
Transformieren (alles, Verschieben, Drehen, Skalieren), Achsen Objekt/Welt, Raster, Attribute übertragen ·
Terrain formen, Bodentextur, Foliage, Info-Layer, Prozedurale Platzierung

**Rechtsklick im Scenegraph:** Umbenennen, Aus-/Einblenden, Mit Kindern einblenden, Fokussieren,
Alles aufklappen · Gruppieren, Auf oberste Ebene verschieben, Freeze Transformations…, Material kopieren,
Attribute kopieren · Löschen

**Rechtsklick im Viewport:** Wireframe / Schattiert, Gitter, Polyanzahl, Terrain, Sichtweite beachten

**Einstellungen:** Darstellung, Navigation, Viewport, Szene, Grafik, Pfade, Werkzeugleiste, Tastenkürzel

---

# Bewertung

**Kurz: Die Grundstruktur ist gut und für GE-Nutzer sofort vertraut.** Datei, Bearbeiten, Einfügen, Ansicht,
Fenster liegen dort, wo man sie erwartet. Schwächen gibt es bei Einheitlichkeit und bei Funktionen, die man
nur an einer Stelle findet.

## Lohnt sich zuerst (klein, deutlich spürbar)

1. **Funktionen nur im Rechtsklickmenü.** Gruppieren, Aus-/Einblenden und Freeze Transformations fehlen unter
   „Bearbeiten“. Wer dort sucht, findet sie nicht. → Dort ergänzen, mit Tastenkürzel.
2. **Duplizieren/Kopieren fehlen im Scenegraph-Rechtsklick**, obwohl man sie dort zuerst sucht. → Ergänzen.
3. **„Konfigurationsdatei anzeigen“ zeigt nichts an**, der Pfad landet nur im Log. „Log-Datei anzeigen“ öffnet
   dagegen den Ordner. → Gleich verhalten.
4. **Doppelter Debug-Eintrag:** „Zeichnungsaufrufe visualisieren“ und „Draw-Calls visualisieren“ schalten
   dieselbe Ansicht. → Einen entfernen (ein Test erwartet derzeit 9 Einträge).
5. **Ansicht und Viewport-Rechtsklick sind nicht deckungsgleich:** „Terrain“ und „Sichtweite beachten“ gibt es
   nur per Rechtsklick. → Auch unter Ansicht → Anzeigen.
6. **„Weiche Schatten umschalten“** ist ein Button mit „✔“ im Text, alles daneben sind Checkboxen. →
   Checkbox „Weiche Schatten“.

## Ordnung und Benennung

7. **„Einfügen“ doppelt belegt:** Menü (neue Objekte) und Bearbeiten → Einfügen (Zwischenablage). → Menü in
   „Erstellen“ umbenennen (entspricht „Create“ im GE).
8. **Einfügen ist unsortiert:** Untermenüs, Dialoge und Objekte gemischt. → Gruppen mit Trennern:
   Objekte (Transform Group, Kamera, Audioquelle, Note) · Licht, Körper · Spline, Spline Oberfläche ·
   Navigation Mesh, PP Höhenmanipulator. Außerdem „Navigations Mesh“ → „Navigation Mesh“.
9. **Deutsch und Englisch gemischt:** Attributes, Terrain Brushes, Ground Textures, Foliage Layers, Framed
   Rotate neben Materialliste, Umgebung, Map-Prüfung. Skriptnamen sind komplett englisch. → Eine Regel
   festlegen. Vorschlag: GE-Fachbegriffe bleiben englisch (Scenegraph, Foliage, Spline), der Rest deutsch.
10. **Fenster-Menü:** 12 Fenster stehen flach oben, gemischt nach Häufigkeit. → Kernfenster (Viewport,
    Scenegraph, Attributes, Material, Log) oben, den Rest in „Werkzeuge ▸“ bzw. „Mod ▸“
    (Mod-Daten, Icons, Animation).
11. **Bearbeiten ist lang und ohne Gliederung im unteren Teil.** → Auswahl-Aktionen (Umbenennen, Löschen,
    Fokussieren, An Klickposition) von Werkzeugen (Attribute übertragen, Ersetzen) trennen.

## Eher Geschmackssache

- Das Debug-Menü ist sehr tief (drei Ebenen). Es spiegelt den GE, ich würde es lassen.
- Ausgegraute Einträge (Dynamik, Occluders, TAA) helfen der Orientierung für GE-Nutzer, sind sonst Ballast.
- Eine Suche über alle Befehle (wie F3 in Blender) wäre bei dem Umfang der größte Komfortgewinn, ist aber
  deutlich mehr Arbeit als die Punkte oben.
