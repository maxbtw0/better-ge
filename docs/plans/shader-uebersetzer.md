# Plan: Allgemeiner Übersetzer für GIANTS-Shader

Stand 2026-12-16. Status: **Etappe 1 umgesetzt** (`crates/render/src/gslc`, `shaders/base.gsl`), Etappen 2–4 offen,
GE-Bildvergleich und Blindtest offen. Stand je Shader: `ROADMAP-SHADER.md`, Format: `docs/format/shaders.md`.

## Ziel
Better GE übersetzt jede GIANTS-Shader-XML beim Laden, auch unbekannte aus Mods. Der Übersetzer kennt dabei keine
Shader-Namen. Er kennt nur die Sprache GSL und die Engine-Umgebung, in die eine Shader-XML ihren Code einfügt.
Was er nicht kann, meldet er mit Datei, Variante und Grund.

## Stand (gemessen)
| | vor Etappe 1 | nach Etappe 1 |
|---|---:|---:|
| Shader vollständig übersetzt (von 77) | 14 | 53 |
| Konfigurationen (Variante × Alpha-Blending, von 712) | 131 | 579 |
| Basegame-Materialien mit Standardvorschau (von 33.663) | rund 5.300 | 71 |

Von den Materialien sind 31.392 übersetzt (2.844 davon mit dem älteren Placeable-Übersetzer), 178 vereinfacht und
2.022 haben einen eigenen Renderpfad. „Übersetzt“ heißt: Code läuft auf der GPU. Ob das Bild stimmt, zeigt erst der
Vergleich mit dem GIANTS Editor.

Messen:
- `cargo test --release -p render coverage_report -- --ignored --nocapture`: Shader und Varianten, Gründe der Fehlschläge.
  `SHADER_DIR=<Ordner>` prüft einen anderen Ordner.
- `cargo test --release -p app material_coverage -- --ignored --nocapture`: alle Materialien der Basegame-i3ds.

## Kernidee: der Basisshader ist selbst GSL
Der Ablauf des Basisshaders steht nicht in Rust, sondern in einer eigenen Vorlage `crates/render/src/shaders/base.gsl` mit markierten
Stellen:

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
| **Engine-Tabelle** (`host.rs`, `gsl_host.wgsl`) | Eine Liste aller Werte und Funktionen der Engine mit Typ, erlaubter Stufe, WGSL-Umsetzung und Status **[V]**/**[H]**. Ein neuer Eintrag steht allen Shadern zur Verfügung. |
| **Szenenwerte** | Wind, Schnee, Nässe, Jahreszeit und Zeit als ein gemeinsamer Puffer. Die Regler der Placeable-Vorschau gelten dann für alle übersetzten Shader. |
| **Auswahl** | Jedes Material mit Shader-XML geht durch den Übersetzer. Eigene Renderpfade (Terrain, Foliage, Ozean, Baum-Impostor) behalten Vorrang, bis die Übersetzung im Bildvergleich besser ist. |

### Reihenfolge der Einfügepunkte
Der Engine-Code ist nicht offen. Drei Quellen grenzen den Ablauf ein:

1. Datenfluss: Schreibt ein Shader `globals.x` in einem Einfügepunkt und liest es in einem anderen, muss der erste
   vorher laufen. Der Test `base_shader_order_matches_data_flow` prüft `base.gsl` dagegen (23 Abhängigkeiten).
2. `baseShader.ogsfx` und `vehicleShader.ogsfx` (Maya-Vorschau) liefern Lichtformeln und vormultipliziertes Alpha.
3. Kommentare in den Shadern: Normale direkt nach `PARALLAX_MAPPING_FS` und Porositätsformel (`buildingShader`),
   Positionen relativ zur Kamera (`streamShader`), Bedeutung von `instance.visibility` (`glowShader`).
4. Bildvergleiche mit dem GIANTS Editor. Was danach offen ist, bleibt **[H]**.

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
| Etappe | Inhalt |
|---|---|
| **1 Fundament** | ✅ |
| **2 Terrain** | Terrain-Abfragen für die `TERRAIN_VT`-Varianten von `buildingShader` und `placeableShader`, `slurryShader`, `sprayerShader`. Danach entfällt `gsl.rs` |
| **3 Szenenbild** | Tiefe und Farbe der Szene: Brechung bei Bächen, Wasserfällen und Abgas, weiche Übergänge, echte Spiegelbilder |
| **4 Texturtypen** | Arrays mit allen Ebenen ✅, Puffer, Cubemaps: Füllgut-Varianten von `wrapBaleShader`, `grainUnloading*`, `levelerShader`, Ebenen von `waterfallShader` |

Nicht über den Übersetzer (9 Shader, 52 Materialien): Terrain, Füllhaufen, Füllflächen, Reifenspuren, Himmel, Regen und
Partikel. Sie brauchen Daten oder Geometrie, die die Engine zur Laufzeit erzeugt.

Grenzen je Programm: 48 Parameter-Plätze (nur gelesene Parameter zählen), 16 Custom-Maps und 16 Interpolatoren. Für das
Basegame reicht das; darüber meldet der Übersetzer den Grund. Ein Puffer variabler Länge war dafür nicht nötig.

Annahmen aus Etappe 1, die der GE-Vergleich klären muss **[H]**: Parallax in einem Schritt mit der Bump-Tiefe als Stärke,
Wirkung der Nässe, `getFresnel`, Projektionen der Detailnormalen. Lampen leuchten immer, weil der Editor die
Tag/Nacht-Bedingung der Nodes (`instance.visibility`) nicht auswertet.

## Prüfung
„Übersetzt“ heißt noch nicht „richtig“. Deshalb vier Stufen:

1. **Abdeckung:** `coverage_report` nach jeder Etappe, die Zahlen kommen in die Roadmap. Kein Shader darf zurückfallen.
2. **Rechenregeln:** `language_semantics_gpu` rechnet kleine GSL-Funktionen mit bekanntem Ergebnis auf der GPU (Matrizen,
   Ganzzahlen, Swizzles, `out`-Parameter, Schleifen). Er fand u. a. falsche Reste negativer Zahlen unter Vulkan.
3. **GPU-Bild:** `shader_gallery` (app) zeigt echte Basegame-Materialien aller Shader auf einer Kugel, unter Vulkan und
   DX12 ohne ungültige Zahlen. `SHADER_GALLERY=<Datei>` speichert die Bilder, `SHADER_ONLY=<Name,…>` wählt aus.
   `vehicle_gpu` mit `BETTERGE_DUMP=<Datei>` vergleicht zwei Stände: 58 von 68 Fahrzeugbildern gleich wie vor Etappe 1,
   zehn mit kleinen Abweichungen an Kanten.
4. **GIANTS Editor:** Testmap mit einem Objekt je Shader, gleiche Kamera und Sonne, Vergleich durch den Nutzer.

## Blindtest mit dem umgebauten FS22-Shader
Als Nächstes dran. Der Shader war während Etappe 1 nicht bekannt.

1. Benötigt: Shader-XML mit eigenen Includes, eine i3d mit Texturen, die ihn verwendet, und ein Screenshot aus dem
   GIANTS Editor.
2. Erster Lauf mit dem unveränderten Commit. Protokoll: übersetzte Varianten, Stand je Variante, fehlende Teile.
3. Bildvergleich für jede verwendete Variante.
4. Nachbesserungen nur in Sprache, Basisshader oder Engine-Tabelle, nie für diesen Shader. Danach erneut
   `coverage_report`.

**Bestanden**, wenn im ersten Lauf alle in der i3d verwendeten Varianten übersetzen und Farbe, Masken und Verformung zum
Screenshot passen. Ein klar benannter fehlender Baustein ist ein Teilerfolg. Ein falsches Bild ohne Meldung ist ein
Fehlschlag.

### Protokoll 2026-12-16 (Commit `f0b09db`, erster Lauf ohne Anpassung)
Mod „Tieflader Goldhofer 5 Asser“ für FS25.

| Shader | Herkunft | Konfigurationen | Ergebnis |
|---|---|---:|---|
| `vehicleShader.xml` | FS22, von Moddern auf `version="5"` umgebaut; 43 Materialien der `Goldhofer.i3d` | 94 / 94 | Übersetzt. Farben, Holz, Leuchten und Warntafeln plausibel, Vulkan und DX12 gleich. Vereinfacht: von den Detail-Arrays (`mArrayDiffuse/Normal/Specular`) nur die erste Ebene |
| `shaders/vehicleShader50keda.xml` | `version="3"`, keine i3d der Mod verwendet ihn | 0 / 32 | Abgelehnt mit „Einfügepunkt MATERIALINFO nicht unterstützt“, Standardvorschau |

Version 3 nutzt eine andere Schnittstelle (`uniform` statt `object.`, `MATERIALINFO`, `START_POS_VS`, `POST_ALBEDO_FS`,
`glossColor`). Ob FS25 solche Dateien überhaupt lädt, ist offen. Kein GE-Screenshot, daher steht der Bildvergleich aus.

### GE-Vergleich 2026-12-16 (Testszenen T14)
Farben, Masken, Detail-Ebenen und Beleuchtung von Tieflader, Molkerei, Vario und 25 Shader-Kugeln stimmen mit dem GIANTS
Editor überein. Zahlen, Korrekturen und offene Punkte: `docs/ge-tests.md`, T14.
