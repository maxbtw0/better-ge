# .i3d (XML) – Reader/Writer

Code: `research/i3dxml/` – `doc.py` (verlustfreies Modell), `canonical.py` (GE-Formatregeln), `attr_order_ge10.json`.

## Verlustfreies Modell [V]
Eigener Tokenizer (kein Standard-XML-Parser, weil der Formatierung verliert): Elemente behalten Attribut-Reihenfolge,
Rohwerte und Whitespace. **5079/5079 Basegame-i3d byte-identisch** (`research/xml_roundtrip.py`), mapUS (179.657 Elemente) in 3,6 s.
- GE schreibt `>` unescaped in Attributwerten (z. B. `<Arg value="@197060>…">`) → Tokenizer ist quote-aware.
- Escaping in Attributen: `&amp; &lt; &quot;` (kein `&gt;`).
- API: `el.get(name)`, `el.set(name, value)` (neue Attribute landen an GEs Position), `el.remove`, `doc.iter(tag)`.

## GE-Formatregeln (canonical writer) [V]
Aus allen 202 echten GE-10-Dateien des Basegames abgeleitet; canonical writer erzeugt **202/202 byte-identisch**
ohne gespeicherte Formatierung (die 6 übrigen „GE-10“-Dateien sind handbearbeitet: CRLF, Kommentare, Doppel-Leerzeichen).
- Prolog `<?xml version="1.0" encoding="iso-8859-1"?>` + Leerzeile, LF, Datei endet mit `\n`, Kodierung iso-8859-1
- Einrückung 2 Leerzeichen pro Ebene, ein Element pro Zeile, keine Textinhalte
- Abschnitte unter `<i3D>`: vor Asset 0, vor Materials / PerInstanceMaterialParameters / Shapes / Dynamics **2 Leerzeilen**,
  sonst 1 Leerzeile; vor `</i3D>` 1 Leerzeile
- Self-closing `/>`; nur Arg, Distance, LayerAttribute, Mask, Object, OccluderLod mit ` />`
- Öffnende Tags Group, Rule, Script mit ` >`
- Immer offen, auch wenn leer: Files, Materials, Material, Shapes, PerInstanceMaterialParameters, UserAttributes,
  FoliageMultiLayer, Objects, Scene, Dynamics, Asset (`<Tag>\n<einrückung></Tag>`)
- Attribut-Reihenfolge je Tag fest, aus GE-10-Dateien widerspruchsfrei ableitbar (`attr_order_ge10.json`, 63 Tags) [V];
  Reihenfolge selten gemeinsam auftretender Attribute nur teilweise bestimmt [H]. Maya-Exporter nutzt andere Reihenfolgen.

## Speicherverhalten von GE [GE, T2–T4]
- Laden + Speichern ändert nur Kamera `persp` und sortiert `<File>` nach filename (Bytevergleich, `$data/…` vor `data/…`).
- Schreibt referenzierte Terrain-Dateien an ihre Pfade zurück – auch `$data/…` ins Basegame!
- .shapes: neuer Seed, andere Entity-Reihenfolge, Collision-Attachments neu gekocht (≈ 616 mit abweichenden, vermutlich
  uninitialisierten Füllbytes), Meshdaten identisch.

## Inhalt mapUS (Tag-Inventar)
Shape 87.328 · TransformGroup 57.826 · ReferenceNode 16.465 · Attribute 5.923 · File 2.395 · Light 2.026 · UserAttribute 1.900 ·
CustomParameter 1.312 · PerInstanceMaterialParameter 960 · Material 662 · …
Offen: Semantik/Defaults aller Attribute (Schema `http://i3d.giants.ch/schema/i3d-1.6.xsd`, GE-Lua-Skripte, Bindings).
