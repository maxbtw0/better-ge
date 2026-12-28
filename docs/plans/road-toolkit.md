# Road Toolkit

Fenster → Map → Road Toolkit. Straßen entstehen aus einer Generierungs-Spline und bleiben darüber jederzeit
bearbeitbar. Vorbild ist das Straßenwerkzeug des LUSH Map Editors. Logik: `crates/scene/src/roads/`, Viewport:
`crates/app/src/road_overlay.rs`, Fenster: `crates/app/src/panels/road_toolkit.rs`.

## Aufbau in der Szene
- `map` → `roads` (wird angelegt, falls nötig). Einstellungen liegen als JSON in UserAttributes, nur ASCII
  und mit `'` statt `"` (siehe `docs/format/i3d-scene.md`, UserAttributes):
  `roads.roadToolkit` = Netz (Linksverkehr, eigene Beläge, Kreuzungen), `roads/splines/<name>.road` = Straße.
- Erzeugt wird in direkte Kinder von `roads` (`roadSource` = Straßen-ID, bei Kreiseln `roadJunction` = Mitte).
- Entscheidungen des Nutzers: Eine verschobene Straße springt beim Generieren an die Spline zurück. Hängt sie woanders
  im Scenegraph, bleibt sie unberührt und es entsteht eine neue. Das Gelände wird nur beim Generieren angepasst und nie
  zurückgesetzt.
- **Gelände:** `splines/<name>.roadGround` merkt sich alle 2 m die ursprüngliche und die erzeugte Höhe. Darauf baut jedes
  weitere Generieren auf, die Straße sinkt also nicht nach. Der vorangestellte Schlüssel zeigt, ob Generieren aussteht.
  Bis dahin zeigt der Viewport die neuen Höhen nur als Vorschau (`height_preview.rs`), die Map bleibt unverändert.
- Verkehrs-Splines liegen unter dem Node mit `onCreate = TrafficSystem.onCreate` (Präfix `roadToolkit_`), weil das
  Spiel sie nur dort liest **[verifiziert an mapUS]**. Fehlt der Node, entsteht er unter `gameplay`.

## Bausteine
- **Fahrbahn und Linien:** terrainDecal-Meshes mit `nonRenderable="true"` (sonst zeigt der GE Mesh und Projektion),
  Reihenfolge über die Höhe (siehe unten). Fahrbahn: `vertexPaintShader`, Variation `alphaNoise_terrainFormat`. Weiße Linien wie im
  Basegame ohne Custom Shader. Vorhandene Materialien `road_*_mat` werden wiederverwendet,
  Anpassungen im Material-Fenster bleiben also erhalten.
- **Kreuzungsfläche:** eigenes Objekt `roads/crossingNN` (`crossing.rs`) mit Belag der durchgehenden Straße und allen
  Linien bis zum Ende der Eckausrundungen. Die Splines laufen unverändert hindurch (Entscheidung des Nutzers), nur Belag
  und Linien der Straßen beginnen erst am Rand der Kreuzung. Was oben liegt, entscheidet im GE
  die Höhe der Meshes (Hinweis des Nutzers, in T29 geprüft): Straße am Boden, Kreuzungslagen ab 0,5 m, Flicken, Fugen und Linien
  um 5,4 m, Dreck ab 6,4 m (`build.rs`, `lift`); jede Lage liegt 4 cm über der vorigen (`pave::STEP`). Befahren wird das Gelände, die
  Belag-Meshes haben keine Kollision. `decalLayer` steigt gleich mit. Zebrastreifen je Zufahrt senken den Gehweg ab, auch am Kreisverkehr.
- **Belag der Kreuzung** (`pave.rs`, `ways.rs`, seit 2026-12-28, Vorlage: 2D-Demo `research/road_junctions/`): Jede Zufahrt ist
  eine eigene Lage mit weichem, unregelmäßigem Rand (Vertex-Alpha), nichts wird gespiegelt oder gestaucht. Der Belag wechselt
  alle 11 m auf einen zufälligen Texturabschnitt, auch auf freier Strecke. Einstellbar: eigener Belag der Kreuzung, Beginn, Übergang
  und Fuge je Zufahrt, eigener Eckradius, Breite und Verziehung der Abbiegestreifen. Loser Belag (Feldweg, Schotter) liegt als
  Dreck über den Linien; die Randlinie der Hauptstraße endet davor oder läuft auf Wunsch darunter durch (`ArmSettings.line`).
- **Flicken und Risse** (`wear.rs`): je Straße (`Road.wear`), Teile `patches` und `seams`, nur auf festem, altem Belag.
- **Rundkurs:** Klick auf den ersten Punkt schließt die Straße (`create_road`: Ende auf dem Anfang). Verkehr fährt nur im Kreis
  (Angabe des Nutzers). Der Anfang der Spline wandert von Kreuzungen weg (`move_loop_starts`), weil dort alle Längen beginnen.
- **Stellplätze zuletzt:** `parkedCars` muss das letzte Kind des TrafficSystem-Nodes sein, sonst verliert das Netz eine Kreuzung.
- **AI-Verkehr:** Abbiegespuren folgen der Verziehung ihres Streifens; ein Test prüft, dass jede Spur auf dem Belag liegt.
- **Mittelinsel:** gepflastert oder frei (`Junction.island`). Frei heißt: kein Mesh, und „Generieren“ lässt Gelände,
  Foliage und Boden dort in Ruhe. Nur ein Streifen am Rand läuft an die Fahrbahn an. Straßenhöhen kommen dort aus
  `roadGround`, nicht aus dem heutigen Gelände, sonst höbe ein selbst gebauter Hügel den Ring an.
- **Kreuzungen:** Straßenende auf einer anderen Straße → T, zwei Straßen schneiden sich → X, beliebiger Winkel. Die
  höhere Straßenart läuft durch. Links-/Rechtsabbieger je Zufahrt, Bauart Kreisverkehr. Die Einstellungen finden ihre
  Kreuzung über die Lage (25 m) wieder.
- **Abschnitte:** Gehweg, Leitplanke, Leitpfosten, Verkehrsinsel. Beginn und Ende zählen in Edit Points der Spline und
  sind im Viewport ziehbar.
- **Beläge:** Basegame-Beläge oder eigene. Im Editor zieht man auf dem Bild die Bänder für Fahrbahn, Seiten- und
  Mittelstreifen. Eigene Beläge merkt sich zusätzlich `%APPDATA%/Better GE/road_surfaces.json`. Pflaster für Gehwege,
  Verkehrs- und Mittelinseln funktionieren genauso (`road_pavings.json`).
- **Gehweg an Kreuzungen:** läuft um die Ecke in die andere Straße, je Kreuzung Länge und je Ecke abschaltbar (`walk.rs`).
- **Leitpfosten:** Standardmodell aus `prefabs/leitpfosten/` neben der EXE oder im Einstellungsordner („Deutsche
  Straßen Leitpfosten“ von **SbSh**). Es wird in den Map-Ordner kopiert (`roads/leitpfosten/`). Das Prefab nennt keine
  Lizenz zur Weitergabe, deshalb liegt es weder im Repo noch im Installer. Modelle sind je Abschnitt austauschbar.

## Offen
- GE-/Spieltest T20, T29 und T30 (`docs/ge-tests.md`), vor allem Verkehr und Reifenspuren je Bodentextur **[Hypothese]**.
- Brücken und Tunnel.
