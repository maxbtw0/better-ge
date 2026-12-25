# Name: Paint by Spline
# Description: Malt Bodentexturen, Foliage oder Info-Layer entlang der ausgewählten Splines oder löscht sie dort
#
# Ein Werkzeug für alles, was sich entlang einer Spline malen lässt. „Aktion“ bestimmt, welche Felder gelten.

import betterGE as ge
import betterGE_tools as tools

NONE = "Keine"
TEXTURE, FOLIAGE, FOLIAGE_TYPE, FOLIAGE_ALL, INFO, INFO_CLEAR = range(6)
ACTIONS = ["Bodentextur malen", "Foliage malen", "Foliage-Typ löschen", "Alle Foliage löschen", "Info-Layer malen", "Info-Layer löschen"]
SIDES = ["both", "left", "right"]


class Texture:
    """Bodentextur mit Beimischung."""

    def __init__(self, box, textures, changed):
        self.textures = textures
        self.texture = box.choice("Textur", textures or [NONE])
        row = box.row()
        self.extra = row.choice("Beimischung", [NONE] + textures, 0, onChange=changed)
        self.share = row.number("Anteil (%)", 30, min=0, max=100, decimals=0)

    def enable(self, on):
        self.texture.setEnabled(on)
        self.extra.setEnabled(on)
        self.share.setEnabled(on and self.extra.getValue() > 0)

    def paint(self, **options):
        name = self.textures[self.texture.getValue()]
        extra = self.extra.getValue()
        share = self.share.getValue() / 100 if extra else 0.0
        n = ge.paintGroundTextureArea(name, share=(share, 1.0), **options)
        if share > 0:
            n += ge.paintGroundTextureArea(self.textures[extra - 1], share=(0.0, share), **options)
        return n


def main():
    textures, types = tools.ground_textures(), tools.foliage_types()
    win = ge.Window("An Spline malen", width=480, height=780)
    refresh = lambda _=None: enable()
    action = win.group("Aktion").choice("Aktion", ACTIONS, TEXTURE, onChange=refresh,
                                        tooltip="Info-Layer löschen setzt die gewählten Kanäle auf 0")

    g = win.group("Streifen")
    row = g.row()
    width = row.number("Breite (m)", 4, min=0.1, max=1000, tooltip="Gesamte Breite")
    gap = row.number("Mitte aussparen (m)", 0, min=0, max=999, tooltip="Breite, die in der Mitte frei bleibt, z. B. für eine Straße")
    row = g.row()
    side = row.choice("Seite", ["Beide", "Links", "Rechts"], 0, tooltip="In Laufrichtung der Spline")
    keep_fields = row.checkbox("Felder aussparen", True, tooltip="Foliage und Info-Layer nicht auf Feldboden malen oder löschen")

    texture = Texture(win.group("Bodentextur"), textures, refresh)
    g = win.group("Ränder der Bodentextur")
    row = g.row()
    edges = row.checkbox("Ränder malen", False, onChange=refresh, tooltip="Zweite Textur, die außen an den Streifen anschließt")
    edge_width = row.number("Breite je Seite (m)", 2, min=0.1, max=500)
    edge = Texture(g, textures, refresh)

    g = win.group("Foliage und Info-Layer")
    row = g.row()
    kind = row.choice("Foliage", types or ["–"])
    state = row.number("Zustand", 1, min=1, max=1023, decimals=0, tooltip="Wachstumsstufe wie im Terrain-Pinsel")
    picker = tools.LayerPicker(g)

    g = win.group("Zufall")
    share = g.number("Dichte (%)", 100, min=0, max=100, decimals=0, tooltip="Anteil der bemalten Fläche bei Foliage und Info-Layern")
    row = g.row()
    patch = row.number("Fleckgröße (m)", 1, min=0, max=100, tooltip="Größe der zufälligen Flecken, 0 = einzelne Pixel")
    fray = row.number("Ausfransen (± m)", 0, min=0, max=50, tooltip="Lässt die Ränder des Streifens unregelmäßig verlaufen")
    seed = tools.seed_row(g)
    info = win.label("Wirkt auf die ausgewählten Splines")

    def enable():
        a = action.getValue()
        ground = a == TEXTURE and bool(textures)
        texture.enable(ground)
        edges.setEnabled(ground)
        edge_width.setEnabled(ground and edges.getValue())
        edge.enable(ground and edges.getValue())
        kind.setEnabled(a in (FOLIAGE, FOLIAGE_TYPE) and bool(types))
        state.setEnabled(a == FOLIAGE and bool(types))
        picker.setEnabled(a in (INFO, INFO_CLEAR))
        if a == INFO_CLEAR:
            picker.named.setEnabled(False)
            picker.value_box.setEnabled(False)
        keep_fields.setEnabled(a != TEXTURE)
        share.setEnabled(a != TEXTURE)

    def paint(splines):
        a = action.getValue()
        half, inner = width.getValue() / 2, gap.getValue() / 2
        if inner >= half:
            return "Die Aussparung ist so breit wie der Streifen"
        options = dict(splines=splines, inner=inner, outer=half, side=SIDES[side.getValue()],
                       patch=patch.getValue(), fray=fray.getValue(), seed=int(seed.getValue()))
        if a == TEXTURE:
            if not textures:
                return "Die Map hat keine Bodentexturen"
            if any(t[2] is None for t in ge.getGroundTextures()):
                return "Die Bodentexturen werden noch geladen, bitte gleich noch einmal"
            n = texture.paint(**options)
            if edges.getValue():
                n += edge.paint(**{**options, "inner": half, "outer": half + edge_width.getValue()})
            return f"{ACTIONS[a]} an {len(splines)} Spline(s): {n} Texel geändert"
        if a in (FOLIAGE, FOLIAGE_TYPE) and not types or a >= INFO and not picker.planes:
            return "Die Map hat keine solche Ebene"
        options["share"] = (0.0, share.getValue() / 100)
        if keep_fields.getValue():
            options["onPlane"] = tools.not_on_fields()
        if a in (FOLIAGE, FOLIAGE_TYPE):
            name = types[kind.getValue()]
            n = ge.paintFoliageArea(name, int(state.getValue()) if a == FOLIAGE else 1, remove=a == FOLIAGE_TYPE, **options)
        elif a == FOLIAGE_ALL:
            n = sum(ge.paintDataPlaneArea(p["id"], 0, **options) for p in ge.getDataPlanes() if p["kind"] == "foliage")
        else:
            plane, group = picker.key()
            n = ge.paintDataPlaneArea(plane, picker.value() if a == INFO else 0, group, **options)
        return f"{ACTIONS[a]} an {len(splines)} Spline(s): {n} Pixel geändert"

    def run():
        splines = tools.usable_splines()
        text = paint(splines) if splines else "Keine passende Spline ausgewählt"
        if splines:
            print(text)
        info.setValue(text)

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Ausführen", run, primary=True)
    enable()


main()
