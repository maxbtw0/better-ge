# `environment.xml` – Tageslicht, Wetter, Nebel

Status: **[V]** verifiziert, **[H]** Hypothese. Grundlage: die Dateien von mapUS, mapEU und mapAS (byte-identisch gelesen und
geschrieben, Test `basegame_files_roundtrip`), die Umgebungsbilder von mapUS und die GE-Skripte `MapToolkitEnvironment.lua` und
`SeasonControl.lua`. Wie das Spiel die Kurven auswertet, liegt verschlüsselt in `dataS.gar`.

Code: `crates/scene/src/environment/` (Werte), `crates/render/src/day.rs` (Darstellung), `crates/app/src/environment.rs`
(Verbindung), Fenster „Umgebung“.

Kein Wert ist bisher mit einem Bild aus dem GE verglichen (offen unter D in [aufgaben.md](../aufgaben.md)). Alles mit [H] beruht auf
Schlüssen aus Dateien und Skripten.

Icons (Fenster „Icons“) benutzen die Vorschau nicht: Licht, Umgebungsbild, Nässe, Schnee und Sichtbarkeitsmasken bleiben fest
(Tests `the_environment_preview_does_not_change_icons`, `preview_conditions_switch_glow_and_visibility_in_place`).

Fundort: `<environment filename="…"/>` in der Map-XML [V]. Fehlt die Datei, gelten in der Vorschau die Werte von mapUS.

## Zeit und Sonne

| Aussage | Status |
|---|---|
| Kurven haben `<key value time>` mit Stunden 0–24 und werden linear gemischt | [H], Aufbau [V] |
| Kurvenstunde 6 = Ende der Nacht, 7 = Tagesbeginn, 19 = Tagesende, 20 = Beginn der Nacht. Die Uhrzeit wird je Tageslänge darauf abgebildet | Stunden [V] (Kommentar in der XML), Abbildung [H] |
| Tageslänge aus Breitengrad und Sonnendeklination am Tag des Jahres | [H] |
| Die Sonne dreht um die Welt-Z-Achse, mittags zeigt sie nach +z (Süden), geneigt um Breitengrad − Deklination | [V]: Die gespeicherten Sonnen aller drei Karten liegen auf diesem Kegel |
| Sonnenaufgang bei +x (Osten) | [H] |
| `sunRotation` begrenzt mit `heightAngleLimitRotation*` das Schlaglicht auf 60°, damit Schatten nicht endlos werden | [H] |

## Umgebungsbilder [V]
`<envMap basePath>` mit 39 `<timeProbe timeHours>`. Datei `<Stunde>_<Minute>_<Sekunde>_C<n>.dds`, `n` = `envMapCloudProbeIndex` der
Wolken-Voreinstellung (1 sonnig, 2 bewölkt, 3 Regen).
- Cube-Map, BC6H, 256², sechs vorgefilterte Stufen, gleiches Format wie `shared/default_env.dds`
- Die Sekunden stammen aus abgeschnittenen Kommazahlen: 6,1 Uhr heißt `6_5_59`. Deshalb die nächste Datei suchen, nicht den Namen bilden
- Gedreht gegen die Welt: Bild-x = Welt-z, Bild-z = −Welt-x, dazu 5,3°
- Enthalten sind Boden, Baumreihe (bis rund 18° hoch) und Mond, aber keine Sonnenscheibe

## Streulicht [V, Verhalten der Engine]
Kugelfunktionen erster Ordnung aus dem Umgebungsbild, nicht dessen letzte Stufe: Die ist in `default_env.dds` nach oben nur halb so hell
(0,087/0,124/0,195 statt 0,195/0,237/0,291). `day_blend.wgsl` berechnet sie neu, der an T15 gemessene Zuschlag entfällt damit.

## Belichtung und Farbe
- Rechenweg der Engine [V, Verhalten der Engine]: Histogramm der logarithmischen Bildhelligkeit, Mittelwert ohne die dunkelsten und
  hellsten Anteile, in Grenzen geklemmt, exponentiell angeglichen. Belichtung = Zielhelligkeit / Mittelwert. Better GE rechnet so in der
  Umgebungsvorschau (`exposure.wgsl`). Eine andere Uhrzeit gilt sofort, nur Kamerafahrten gleichen sich an
- `autoExposure` = Zielhelligkeit und Grenzen der Belichtung in Blendenstufen [H]
- Anteile 10–90 % und Geschwindigkeit 3 (heller) und 1 (dunkler) je Sekunde kommen in der Engine aus dem Programm [H]. Anhaltspunkt:
  mapUS im Hof mittags 1,55, mit 80–95 % nur 0,93; `fixedExposure` der Karte nennt für dieselbe Zeit 1,3
- `colorGrading*.xml`: Schatten, Mitten, Lichter je mit Sättigung, Kontrast, Gamma, Verstärkung. Namen wie in der Unreal Engine,
  Rechnung im Farbraum AP1 [V, Verhalten der Engine]. Danach folgt die Filmkurve mit fünf Werten aus dem Programm, angepasst an elf
  GE-Aufnahmen (`tonemap.wgsl`, docs/ge-tests.md)
- Lichtdurchlass der Wolken aus Bedeckung und `densityScale` geschätzt [H]

## Sichtbarkeitsmasken
Bits: [ge-programmordner.md](../reference/ge-programmordner.md).
- `weatherRequiredMask`: je Gruppe (Wetter, Tageszeit, Jahreszeit) muss eines der genannten Bits gelten. Anders wären Nodes mit
  `0x31` (SUN, CLOUDY, DAY) oder `0x6` (RAIN, HAIL) aus mapUS nie sichtbar [H]
- `weatherPreventMask`: jedes genannte Bit verbietet [H]
- Scheitert eine Node nur an der Tageszeit, bleibt sie sichtbar und der Shader schaltet das Leuchten ab [H, Leuchten V an T14c]

## Shader-Werte (`SeasonControl.lua`) [V]
`cShared0` Wind (1 = 28 m/s), `cShared1/2` Windrichtung x/z, `cShared3` Jahreszeit (0 = Juni, 1 September, 2 Dezember, 3 März),
`cShared4` Schnee, `cShared5` Nässe.

## Nebel
`<fog><heightFog>` je Jahreszeit: `groundLevelDensity` und `maxHeight` mit `min`/`max` [V]. Liegt das ganze Gelände über
`maxHeight#max`, ist der Nebel nie zu sehen; das meldet „Nebelhöhe prüfen“ wie der GE [V]. Die Dichte nimmt mit der Höhe
exponentiell ab, unter Höhe 0 bleibt sie voll [V]. Better GE nimmt am Boden Dichte · 0,01 je Meter und an der Oberkante 1 % davon
an [H]: Den Dämpfungswert übergibt das Programm, er steht weder in den Shadern noch in den Lua-Skripten. `groundFog` wird nicht gezeigt.
