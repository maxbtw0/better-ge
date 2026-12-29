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

## Belichtung und Farbe
- `autoExposure` = Zielhelligkeit und Grenzen in Blendenstufen [H]. Better GE schätzt die Helligkeit der Szene aus Sonne und Himmel,
  damit sich das Bild beim Schwenken nicht ändert
- `colorGrading*.xml`: Schatten, Mitten, Lichter je mit Sättigung, Kontrast, Gamma, Verstärkung. Namen wie in der Unreal Engine,
  Rechnung im Farbraum AP1 [V, Verhalten der Engine]. Die Filmkurve danach hat dort eigene Werte aus dem Programm; Better GE
  bleibt bei der an T14a gemessenen ACES-Kurve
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
an [H]. `groundFog` wird nicht gezeigt.
