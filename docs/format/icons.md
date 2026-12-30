# Shop-Bilder und Mod-Icons

Grundlage: alle 1277 `store_*.dds` des Basegames (FS25, Dezember 2026) sowie 54 Mod-Icons und 306 Shop-Bilder aus dem
Mod-Ordner des Nutzers, ausgelesen über Header und dekodierte Pixel. **Verifiziert** = an diesen Dateien gemessen.

## Dateiformat (verifiziert)

| | Shop-Bild (`<storeData><image>`) | Mod-Icon (`<iconFilename>`) |
|---|---|---|
| Größe | 512×512 (1 Ausnahme: `store_empty` 256×256) | 256×256 (49 von 54), sonst 512×512 |
| Kompression | BC7, DX10-Kopf, `DXGI_FORMAT` 98 (`BC7_UNORM`, nicht `_SRGB`) | DXT1 ohne Alpha (53 von 54) |
| Mipmaps | keine (1243 von 1277), sonst 3, 4 oder 6 Stufen | keine (47 von 54) |
| Alpha | ja, Farbe **nicht** vormultipliziert | nein, deckender Hintergrund |

- Kopf der Basegame-Bilder: Flags `0x21007` (auch ohne weitere Stufen mit `MIPMAPCOUNT`), Pitch 0, Caps `0x1000`,
  DX10: 98, 3, 0, 1, 0. DXT1-Icons: Flags meist `0xa1007`, Größe der Daten im Pitch-Feld.
- Shop-Bilder in Mods: 77 % ebenfalls BC7, 22 % DXT5 (teils mit voller Mip-Kette). Beides wird im Spiel geladen.
- XMLs nennen oft `.png`, im Mod liegt nur die `.dds` daneben (142 von 306 Shop-Bildern). Das Spiel ersetzt die Endung.
- Durchsichtige Pixel sind Schwarz mit Alpha 0. Kantenpixel tragen die volle Objektfarbe, kein dunkler Saum.
- Better GE schreibt genau diese Köpfe (Test `basegame_store_images_survive_recompression`: Kopf byte-gleich; Originale
  dekodiert und neu komprimiert: Median 44 dB, schlechtestes Bild 37,6 dB).

### Kopf aller GIANTS-Texturen (verifiziert am Basegame und an `textureTool.exe` aus GE 10.0.14)

| Offset | Wert | Bedeutung |
|---|---|---|
| 32 | `0x288ae8d9` | Kennung des Texture-Tools |
| 40 | `0xC` / `0x8` | mit / ohne Alpha (BC7: beides, BC1 und BC4: `0x8`) |
| 44 | 16 Byte | Prüfwert des Originalbilds. Gleiche BC-Daten aus verschiedenen Bildern haben verschiedene Werte, aus der DDS lässt er sich also nicht nachrechnen. Better GE schreibt einen eigenen Wert je Bild |
| 108 | `0x401000` | Caps mit Mip-Stufen, `0x1000` ohne |

Spiel-Log vom 30.12.2026 zu Dateien ohne diese Felder: „(BC7) has undefined channel count, assuming 3 channels“ und
„mipmap count 0 vs 8“. Ohne `0x400000` in den Caps liest die Engine nur die erste Stufe, auch wenn die Anzahl im Kopf
steht. In einem Textur-Array passt die Datei dann nicht zu den anderen. BC1 ohne Kennung meldet das Spiel nicht.

## Bildaufbau (verifiziert)

| Median, 512 px | Fahrzeuge (611) | Gebäude (410) |
|---|---|---|
| Rand links / rechts samt Schatten | 35 / 30 px | 39 / 38 px |
| Rand unten | 0 px (97 % höchstens 4 px) | 0 px (84 %) |
| Breite des Inhalts samt Schatten | 87 % | 85 % |

- Der Inhalt ist **samt Schatten** waagerecht zentriert (Gebäude: Abweichung im Median 1 px) und steht am unteren Rand.
  14 % der Gebäude und 54 % der Kleinobjekte sind stattdessen senkrecht zentriert.
- Bodenschatten: Schwarz mit Alpha 51 (20 %), fällt im Bild nach links, Licht also von rechts oben.
- Fahrzeuge zeigen ihre Front im Bild nach links zum Betrachter.

## GIANTS Icon Generator (10.0.5)

Startet den GIANTS Editor und zeichnet dort. Aus Anleitung und gespeicherten Einstellungen
(`Dokumente/My Games/FarmingSimulator2025/fsIconGenerator/config_*.ini`):

- Shop-Bild und Mod-Icon: `render_res = 2048`, `final_icon_res = 512`, DDS, Schatten an, `camera_y_rot = -226`,
  `camera_x_rot = -4`. Nur beim Mod-Icon `center_icon = True`.
- 360-Grad-Bilder: 30 Bilder mit 4096 px, JPG, Y 22°, X −15°. Website: 200 px, Y 26°, X −4°.
- „Automatic Height“ legt den niedrigsten Punkt des Fahrzeugs auf Höhe 0. „Advanced Bounding Box“ nimmt alle Shapes statt
  nur der Kollisionen für die Größe; wir messen immer am gezeichneten Bild und brauchen den Schalter nicht.

## Better GE im Vergleich

Gemessen mit `ge.renderIcon` an Originalbildern des Basegames, auf den deckenden Umriss eingepasst.

- **Kamera:** `camera_y_rot = -226` ist bei uns 46° um die Hochachse (0 = genau von vorn). Damit deckt sich der Umriss von
  `barn02` zu 98 % mit dem Original. GIANTS hat nicht jedes Bild so aufgenommen: `farmHouse01` passt erst bei etwa
  −296° und Neigung 0° (96 %).
- **Öffnungswinkel:** nicht bekannt und offenbar nicht einheitlich (Scheune 15–30°, Farmhaus etwa 45°). Unsere Vorgabe 30°
  ist ein Mittelweg, **Hypothese**.
- **Licht:** An `weight750`, `barn02` und `farmHouse01` passen Schattenlänge und Helligkeit übereinstimmend bei Licht 22° von
  rechts, 35° hoch, Stärke 1,2 in unserem Renderer. Die Werte des GIANTS-Tools selbst sind nicht bekannt.
- **Boden:** Bei `barn02` ist im Original nichts unter Höhe 0 zu sehen (Fundament). Unser Boden verdeckt es ebenso, außer
  mit „Automatische Höhe“.

## Bedienung im Fenster „Icons“

- **Ganze i3d** und **Auswahl** verwenden den aktuellen Editorstand samt Sichtbarkeit. Für ein Mod-Icon lassen sich
  bis zu 36 ausgewählte Objekte einzeln ins Raster einpassen. Eine optionale Beschriftung sitzt auf einem dunklen
  Streifen unten. Bei Bedarf das Motiv über „Verschiebung“ etwas höher setzen.
- **Aus Shop-XML laden** verwendet die gespeicherte I3D des Eintrags und eine eigene Szene im Speicher.
  „Aktualisieren“ liest die Dateien neu. Bei **Alle Shop-Einträge speichern** gilt für jedes Motiv der Bildpfad
  seiner XML. Bei gleichen Zielen einzeln speichern. Das Basegame bleibt schreibgeschützt.
- Beim Wechsel zum **Mod-Icon** bleibt die Fahrzeugauswahl erhalten. Der Hintergrund **Basis-Mod-Icon** verwendet
  dieselbe eingebettete DDS wie „Neuer Mod aus Spielinhalt“. Der Test `mod_icon_uses_assistant_dds` vergleicht
  die dekodierten Pixel vor dem Überlagern des Motivs. Eigene Bilder, Farben und Transparenz bleiben wählbar.
- **360°-Serie** zeichnet 2 bis 360 Bilder ab der eingestellten Drehung. Bei 30 Bildern beträgt der Schritt 12°.
  Die Dateien heißen beispielsweise `store_plow_001.dds` bis `store_plow_030.dds`. Abbrechen lässt bereits
  geschriebene Bilder stehen. Jedes Bild wird separat eingepasst, die Größe kann beim Drehen variieren.

## Fenster → Fahrzeug → Config-Vorschau

1. Fahrzeug-I3D öffnen. Die passende Shop-XML wird aus den Einträgen des Projekts ausgewählt. Fehlt der
   Shop-Eintrag, lässt sich die zur offenen I3D gehörende Datei über „Fahrzeug-XML wählen …“ laden.
2. Variante pro Gruppe mit den Pfeilen durchgehen oder direkt auswählen. Die Gruppen folgen der Reihenfolge im Shop.
   Bei Reifen aus dem Radkatalog wählst du den Hersteller, der Editor verwendet dessen erstes passendes Modell.
   Das Fenster zeigt die Bezeichnungen aus der Fahrzeug-XML, aufgelöste Mod-Texte und bekannte Spieltexte. Für
   unbekannte Textschlüssel zeigt es einen lesbaren Namen aus dem Schlüssel an. Aufpreise stehen bei der Variante,
   sofern die XML sie angibt. Im Tooltip steht der XML-Gruppenname. „Standard“ setzt die Auswahl für diese XML zurück.
3. Eine neue Variante schaltet **„Live-Vorschau am Modell“** ein. Der Viewport zeigt Sichtbarkeiten, Klappstellung,
   Lack, Räder und Anbauteile. Räder folgen ihrem Node, ein Klick auf ein Rad wählt ihn aus. Über den Haken oben
   schaltest du auf den Bearbeitungsstand der offenen I3D zurück. Beim Schließen des Fensters oder Start
   einer anderen Vorschau (Animation, Placeable Toolkit) endet die Live-Vorschau ebenfalls. Die Variantenwahl dient
   nur der Anzeige und dem Bildexport.
4. „In Icons öffnen“ zeichnet dieselbe Auswahl als Shop-Bild aus den gespeicherten Dateien. Einstellungen gelten pro
   XML bis zum Dokumentwechsel. Bei einem Stapel zählt für jede XML die zuletzt gewählte Variante, sonst die Vorgabe.

Mit Python lässt sich die Vorschau über `ge.setConfigPreview` steuern. Die Variantennummern in `configs` beginnen
bei 1. `colors` nimmt pro Farbgruppe einen Vorlagennamen oder drei lineare RGB-Werte zwischen 0 und 1 entgegen.
Über `brand` und `tire` lässt sich das Reifenmodell festlegen, sofern die Bereifung ein frei wählbares Modell unterstützt.

```python
import betterGE as ge

ge.setConfigPreview(configs={"wheelConfiguration": 2}, colors={"rimColorConfiguration": (0.5, 0, 0)})
```

Beide Wege verwenden `vehicle::Config` und denselben `vehicle::Plan`: Der Icon-Export baut ihn mit `vehicle::assemble` in
eine eigene Szene ein, die Live-Vorschau (`vehicle::live`) legt ihn nur über die Anzeige. **Verifiziert im Renderer** mit
`icons::shop::tractor_shop_gpu` am Fendt Vario 700 sind grüner Lack sowie der Wechsel von roten auf schwarze
Felgen. Der Test wechselt auch auf die mittlere Bereifung und prüft die Kopplung von Motor und Verbrauch.
Die Vererbung von Radattributen über `baseConfig` und die Erkennung von Zyklen sind durch Modultests abgedeckt.

**Verifiziert am CLAAS Jaguar 990 TT** mit `jaguar_effects_gpu` sind neun Auswurfeffekte. Die Shop-Szene
schließt die über `effectNode` und `i3dMapping` zugeordneten Geometrien vor dem Einpassen aus. Die direkte
I3D-Ansicht im Icon-Fenster erkennt typische Shape-Namen wie `pipe01Effect03` und `pipe01EffectInside02`
auch ohne XML (Heuristik). Der Viewport bleibt unverändert. Beim Jaguar liegt der Ursprung des Laufwerks am
ersten Rad in `linkWheelNodes`. Der Test vergleicht die Weltpositionen beider großen Räder auf beiden Seiten
mit ihren Aufhängungen in der I3D (Abweichung unter 2 mm). Bei anderen Fahrzeugen ist die Übertragung dieser
Regel eine Hypothese.

### Lack und Reifen

- `materialSlotName` meint den Slotnamen aus der `.i3d.shapes`, nicht den Namen des Materials: Beim Vario 700 heißt der
  Slot `mainGrid_mat`, das Material `vario700Grid_mainGrid_mat`. Ohne Slotnamen gilt der Materialname.
- `materialTemplateName` setzt Farbe, Glätte, Metall, Klarlack, Porosität und die drei Detail-Texturen. Fehlende Werte
  kommen aus der Elternvorlage, sonst gelten Glätte und Metall 1, der Rest 0. `materialTemplateUseColorOnly` übernimmt nur
  die Farbe. **Verifiziert im Renderer** am Vario 700: „Design Line“ (silberner Auspuff, hellerer Grill), „Black Beauty“
  und die Schriftzüge 720 bis 728 je Motor.
- Farbgruppen (`baseColor`, `designColor`, `rimColor`) lackieren die Slots ihrer `<material>`-Elemente mit der gewählten
  Farbe. Felgen und Naben folgen `rimMaterial`, `hubMaterial` usw. unter `<wheels>`. Durch Modultests abgedeckt.
- Hinter den Farbvarianten aus der XML folgen 34 Standardfarben aus den Vorlagen des Grundspiels, auch ohne
  `useDefaultColors`. Über „Eigene Farbe“ oder den Farbwähler daneben lässt sich der Farbton frei einstellen.
- Zwillingsräder (`additionalWheel`) und Radgewichte erscheinen in der Vorschau und im Shop-Bild. Wenn die Rad-XML
  einen `connector` definiert, wird auch das Verbindungsstück geladen. Der Modultest `twin_wheels_are_joined_by_a_connector`
  prüft Position und Abmessungen an einem synthetischen Zwillingsrad.
- Reifen (**Hypothese**, die Auswahlregel des Spiels liegt nicht offen): Zur Wahl stehen Modelle der `tireCategories`, die
  alle `dimensions` haben. `tireCombination` schränkt nur den genannten Hersteller ein, `names="-"` sperrt ihn. Hat kein
  Modell eines Herstellers alle Größen, ergänzen andere Modelle die fehlenden. `numDynamicConfigurations` wird nicht
  angewendet, das Fenster kann also mehr Modelle zeigen als das Spiel. `basegame_wheel_configurations_have_tires` findet
  für alle 635 Bereifungen des Basegames mit Dimensionen mindestens einen Reifen.

### Klappstellungen

In der Config-Vorschau und bei „Aus Shop-XML laden“ im Icon-Fenster erscheint die Gruppe „Klappstellungen“,
sobald die gewählte Variante eine Klappanimation oder ein bewegliches Rohr hat. 0 % entspricht der
Transportstellung, 100 % der Arbeitsstellung. Gerät und Rohr sind getrennt regelbar. Bei automatisch
schwenkenden Rohren lässt sich die Richtung innerhalb der XML-Grenzen einstellen. Die Vorschau beginnt
eingeklappt. Als Schwenkwinkel sind −90° vorgewählt. Der Export übernimmt die angezeigte Stellung.

**Verifiziert an den XMLs und im Szenenmodell** mit `orbis_and_evion_fold_in_opposite_directions` sind
die gegenläufigen Klappanimationen von ORBIS 900 und EVION 450 sowie die Rohrdrehung des EVION.
Der GPU-Test des Jaguar prüft die Anhebung des langen Rohrs auf 22°. Für andere Fahrzeuge sind die
Interpretation der Klapprichtung aus den Betriebsgrenzen, die lineare Interpolation der XML-Abschnitte
und die Nachführung einfacher Teleskopzylinder Annäherungen (Hypothesen). Die Vorschau simuliert keine
Spielphysik und führt keine Lua-Skripte aus.

### Grenzen der Vorschau

Materialvorlagen, die nur ein Mod mitbringt, liegen außerhalb der Vorlagenbibliothek der Vorschau.

Die Standardauswahl ist eine Annäherung (Hypothese). Pro Gruppe gilt `isDefault="true"`, sonst die erste
Variante. Der Editor wertet Sichtbarkeiten aus `objectChange` aus. Bei Rädern verwendet er die angegebene Datei
oder den gewählten Reifen aus dem Radkatalog. Er lädt Reifen, Felgen, Naben und verknüpfte Leuchten
und verwendet bekannte Materialvorlagen für die Farbe. Das Spiel kann andere Reifenmarken, Sonderfelgen,
Anbaupositionen und Lackierungen wählen. Explizite Verweise wie `consumerConfigurationIndex` werden bei der Auswahl
übernommen. Reine Leistungsdaten ändern das Bild nicht. Skripte und dynamische Konfigurationsabhängigkeiten des Spiels werden
nicht ausgeführt. Vor dem Überschreiben des Originals die Vorschau prüfen.
