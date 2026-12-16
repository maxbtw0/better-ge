# Plan: Allgemeiner Übersetzer für GIANTS-Shader

Stand 2026-12-16. Status: **Konzept, noch nicht umgesetzt.** Baut auf `crates/render/src/gslc` auf (bisher nur für
`vehicleShader` eingeschaltet). Stand je Shader: `ROADMAP-SHADER.md`, Format: `docs/format/shaders.md`.

## Ziel
Better GE übersetzt jede GIANTS-Shader-XML beim Laden, auch unbekannte aus Mods. Der Übersetzer kennt dabei keine
Shader-Namen. Er kennt nur die Sprache GSL und die Engine-Umgebung, in die eine Shader-XML ihren Code einfügt.
Was er nicht kann, meldet er mit Datei, Variante und Grund.

## Ausgangslage (gemessen)
`cargo test --release -p render coverage_report -- --ignored --nocapture` übersetzt alle Varianten der 77 Shader in
`data/shaders`, jeweils mit und ohne Alpha-Blending und mit belegten Custom-Maps:

- **14 von 77 Shadern** vollständig, **131 von 712 Konfigurationen**, davon 68 `vehicleShader`.
- 13 dieser Shader (u. a. `colorShader`, `windShader`, `alphabetShader`) nutzt der Editor trotzdem nicht, weil
  `gsl_kind` in `crates/app/src/textures.rs` den Übersetzer nur für `vehicleShader` und ähnliche Kopien wählt.
- `placeableShader` läuft über einen zweiten Übersetzer (`gsl.rs`), der bekannte Codemuster erkennt. Im allgemeinen
  Übersetzer gelingt davon bisher keine der 88 Konfigurationen.

Der Test meldet je Konfiguration nur den ersten Fehler. Den gesamten Bedarf schätzt `python research/shader_gaps.py`:

| Bereich | Was fehlt (Zahl der betroffenen Shader) |
|---|---|
| Sprache | Texturen als Funktionsparameter (14), eigene Strukturen (12), `out`/`inout` (6), `float4x3` (5), `clip`/`discard` (4) |
| Einfügepunkte | 36 aktive ohne Unterstützung, am häufigsten `POST_WETNESS_FS` (14), `FINAL_POS_FS` (8), `GET_NORMAL_FS`, `POST_GET_LIGHTING_FS`, `GET_DEFAULT_TEXCOORDS_VS` (je 6), Parallax (5) |
| Engine-Werte | Kameramatrizen (22), Schneehöhe `cShared4` und `cWetness` (je 15), `viewDir` (10), `facing` (9), Wind `cShared0–2`, Jahreszeit `cShared3` |
| Engine-Funktionen | `getWorldPosition` (11), Szenentiefe (8), `getFresnel` (7), `tex2DSampleGrad` (7), Puffer (7), Regenabschattung (6), Terrain-Abfragen (3–4) |

Zwei Fehler im vorhandenen Aufbau würden auch fertig übersetzte Shader falsch darstellen:

- **Lokale Variablen gehen verloren.** Jeder Einfügepunkt bekommt einen eigenen Block. `ghostShader` deklariert `mMask`
  in `START_FS` und liest es in `FINAL_POS_FS`, also teilen sich die Einfügepunkte in der Engine einen Funktionsrumpf.
- **Unbekannte Makros in `#if` gelten als 0.** Dadurch ist `GEOMETRY_TYPE == GEOMETRY_FOLIAGE` immer wahr und ein
  normales Mesh bekäme den Foliage-Zweig.

## Kernidee: der Basisshader wird selbst GSL
Heute steht der Ablauf des Basisshaders als WGSL-Text in `gslc::compile`, und jeder neue Einfügepunkt braucht Rust-Code.
Stattdessen gibt es eine eigene Vorlage `crates/render/src/shaders/base.gsl` mit markierten Stellen:

```hlsl
float3 normal = getNormalFS(In, globals, instance, object);
#if defined(ALBEDO_MAP)
    float4 base = SAMPLE_ALBEDO(ALBEDO_MAP_TEXCOORDS);
#endif
@inject POST_DIFFUSE_COLOR_FS
@inject POST_WETNESS_FS
```

Der Übersetzer setzt den Code der XML ein und schickt das Ganze durch Präprozessor, Parser und Typprüfung. So wirken
Defines aus `SHARED_START`, gemeinsame lokale Variablen und Makros wie `ALBEDO_MAP_LAYER` ohne Sonderfälle. Ein neuer
Einfügepunkt ist meist eine Zeile in der Vorlage.

```
Shader-XML + Includes ─┐
                       ├─ Präprozessor ─ Parser ─ Typprüfung ─ WGSL ─ Naga-Prüfung ─ Pipeline, Cache
base.gsl (unsere) ─────┘                              │
                                     Engine-Tabelle (Werte, Funktionen, Texturen)
```

| Baustein | Aufgabe |
|---|---|
| **Sprache** (`syntax.rs`, `emit.rs`) | GSL vollständig statt nur das bisher Benötigte. Funktionen mit Textur- oder Puffer-Parametern werden je Aufruf mit der konkreten Textur erzeugt. |
| **Basisshader** (`base.gsl`) | Ablauf von Vertex- und Pixel-Shader, Standardverhalten und Reihenfolge der Einfügepunkte. |
| **Engine-Tabelle** | Eine Liste aller Werte und Funktionen der Engine mit Typ, erlaubter Stufe, WGSL-Umsetzung und Status **[V]**/**[H]**. Ein neuer Eintrag steht allen Shadern zur Verfügung. |
| **Szenenwerte** | Wind, Schnee, Nässe, Jahreszeit und Zeit als ein gemeinsamer Puffer. Die Regler der Placeable-Vorschau gelten dann für alle übersetzten Shader. |
| **Auswahl** | Jedes Material mit Shader-XML geht durch den Übersetzer. Eigene Renderpfade (Terrain, Foliage, Ozean, Baum-Impostor) behalten Vorrang, bis die Übersetzung im Bildvergleich besser ist. |

### Reihenfolge der Einfügepunkte
Der Engine-Code ist nicht offen. Drei Quellen grenzen den Ablauf ein:

1. Datenfluss: Schreibt ein Shader `globals.x` in einem Einfügepunkt und liest es in einem anderen, muss der erste
   vorher laufen. Über alle 77 Shader ergibt das eine prüfbare Teilordnung, gegen die ein Test `base.gsl` prüft.
2. `baseShader.ogsfx` und `vehicleShader.ogsfx` (Maya-Vorschau) liefern Lichtformeln.
3. Bildvergleiche mit dem GIANTS Editor. Was danach offen ist, bleibt **[H]**.

### Wenn etwas fehlt
Das Material-Fenster zeigt den Stand der Übersetzung:

- **Vollständig:** alle aktiven Blöcke sind übersetzt.
- **Teilweise:** Es fehlt nur ein Zusatz wie Brechung oder Bildschirm-Spiegelung. Der Rest wird gezeigt, der fehlende
  Block namentlich genannt. Erlaubt nur, wenn kein anderer Block dessen Werte liest.
- **Standardvorschau:** wie heute, aber mit Grund im Fenster statt nur im Log.

### Verworfen: GSL → HLSL → DXC
GSL ähnelt HLSL, DXC würde uns Parser und Typprüfung abnehmen. Dafür bräuchten wir DXIL für DX12 und SPIR-V für Vulkan,
müssten Bindungen von Hand abgleichen und verlören die Prüfung durch Naga. Die fehlenden Sprachmittel sind überschaubar,
deshalb bleibt es bei WGSL.

## Etappen
Zahlen aus `shader_gaps.py` (Textanalyse, also Schätzung). Materialien = Vorkommen in den Basegame-i3ds, gesamt 33.663.

| Etappe | Inhalt | Shader danach | Materialien danach |
|---|---|---:|---:|
| heute | `vehicleShader` und `placeableShader` (eigener Übersetzer) im Editor | 2 | 26.358 (78 %) |
| **1 Fundament** | `base.gsl`, restliche Sprache, Szenenwerte, Parallax, Nässe, Instanzwerte, automatische Auswahl. Bringt u. a. `glowShader`, `decalShader`, `colorShader`, `translucencyShader`, `treeTrunkShader` | 39 + Placeable | 30.452 (90 %) |
| **2 Terrain** | Terrain-Abfragen und Regenabschattung für `buildingShader`, `vertexPaintShader`, `placeableShader`. Danach entfällt `gsl.rs` | 45 | 31.540 (94 %) |
| **3 Szenenbild** | Tiefe und Farbe der Szene: `mirrorShader`, `streamShader`, Abgas, Gülle | 54 | 31.741 (94 %) |
| **4 Texturtypen** | Arrays mit allen Ebenen, Puffer, Cubemaps: `tireMudShader`, `motionPathShader`, `wrapBaleShader`, `waterfallShader` | 68 | 33.611 (99,8 %) |

Nicht über den Übersetzer (9 Shader, 52 Materialien): Terrain, Füllhaufen, Füllflächen, Reifenspuren, Himmel, Regen und
Partikel. Sie brauchen Daten oder Geometrie, die die Engine zur Laufzeit erzeugt.

Grenze bei Mods: höchstens 24 Parameter-Plätze, 12 Custom-Maps und 16 Interpolatoren je Programm. Etappe 1 legt die
Parameter in einen Puffer variabler Länge. Die anderen beiden Grenzen werden gemeldet.

## Prüfung
„Übersetzt“ heißt noch nicht „richtig“. Deshalb vier Stufen:

1. **Abdeckung:** `coverage_report` nach jeder Etappe, die Zahlen kommen in die Roadmap. Kein Shader darf zurückfallen.
2. **Rechenregeln:** kleine GSL-Ausdrücke mit bekanntem Ergebnis auf der GPU (Matrixzeilen, `fmod`, Ganzzahldivision,
   Swizzles, Umwandlungen, `out`-Parameter).
3. **GPU-Bild:** je Shader rendern, keine ungültigen Zahlen, geänderte Parameter müssen das Bild sichtbar ändern.
   `vehicleShader` und `placeableShader` müssen dem heutigen Ergebnis entsprechen.
4. **GIANTS Editor:** Testmap mit einem Objekt je Shader, gleiche Kamera und Sonne, Vergleich durch den Nutzer.

## Blindtest mit dem umgebauten FS22-Shader
Der Shader bleibt ungesehen, bis Etappe 1 committet ist. Sonst wäre er nur ein weiterer Entwicklungsfall.

1. Benötigt: Shader-XML mit eigenen Includes, eine i3d mit Texturen, die ihn verwendet, und ein Screenshot aus dem
   GIANTS Editor.
2. Erster Lauf mit dem unveränderten Commit. Protokoll: übersetzte Varianten, Stand je Variante, fehlende Teile.
3. Bildvergleich für jede verwendete Variante.
4. Nachbesserungen nur in Sprache, Basisshader oder Engine-Tabelle, nie für diesen Shader. Danach erneut
   `coverage_report`.

**Bestanden**, wenn im ersten Lauf alle in der i3d verwendeten Varianten übersetzen und Farbe, Masken und Verformung zum
Screenshot passen. Ein klar benannter fehlender Baustein ist ein Teilerfolg. Ein falsches Bild ohne Meldung ist ein
Fehlschlag.
