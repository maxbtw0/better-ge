# Name: Paint Ground Texture by Spline
# Description: Malt Bodentexturen entlang der ausgewählten Splines, Mitte und Ränder getrennt, mit zufälliger Mischung
#
# Fasst paintTerrainBySpline (GIANTS), Spline Paint Panel und das Malen im Map Toolkit zusammen.

import betterGE as ge
import betterGE_tools as tools

NONE = "Keine"


class Zone:
    """Textur mit Beimischung für die Mitte oder die Ränder."""

    def __init__(self, box, title, textures, width, tooltip):
        self.on = box.checkbox(title, True, onChange=self.enable)
        self.width = box.number("Breite (m)", width, min=0.1, max=500, tooltip=tooltip)
        self.texture = box.choice("Textur", textures or [NONE])
        self.extra = box.choice("Beimischung", [NONE] + textures, 0, onChange=self.enable)
        self.share = box.number("Anteil (%)", 30, min=0, max=100, decimals=0)
        self.follow = []
        self.textures = textures

    def enable(self, _=None):
        on = self.on.getValue()
        for w in [self.width, self.texture, self.extra] + self.follow:
            w.setEnabled(on)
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
    textures = tools.ground_textures()
    win = ge.Window("Bodentextur an Spline", width=440, height=700)
    middle = Zone(win.group("Mitte"), "Mitte malen", textures, 6, "Gesamte Breite in der Mitte")
    box = win.group("Ränder")
    edges = Zone(box, "Ränder malen", textures, 2, "Breite auf jeder Seite, schließt an die Mitte an")
    side = box.choice("Seite", ["Beide", "Links", "Rechts"], 0, tooltip="In Laufrichtung. Für zwei verschiedene Ränder zweimal malen")
    edges.follow.append(side)

    g = win.group("Zufall")
    patch = g.number("Fleckgröße (m)", 1.5, min=0, max=100, tooltip="Größe der Flecken der Beimischung, 0 = einzelne Texel")
    fray = g.number("Ausfransen (± m)", 0.3, min=0, max=50, tooltip="Lässt die Ränder der Streifen unregelmäßig verlaufen")
    seed = tools.seed_row(g)
    info = win.label("Wirkt auf die ausgewählten Splines")
    middle.enable()
    edges.enable()

    def run():
        if not (middle.on.getValue() or edges.on.getValue()):
            info.setValue("Mitte oder Ränder einschalten")
            return
        splines = tools.usable_splines()
        if not splines or not textures:
            info.setValue("Keine passende Spline ausgewählt" if textures else "Die Map hat keine Bodentexturen")
            return
        if any(g[2] is None for g in ge.getGroundTextures()):
            info.setValue("Die Bodentexturen werden noch geladen, bitte gleich noch einmal")
            return
        half = middle.width.getValue() / 2
        shared = dict(splines=splines, patch=patch.getValue(), fray=fray.getValue(), seed=int(seed.getValue()))
        n = middle.paint(outer=half, **shared) if middle.on.getValue() else 0
        if edges.on.getValue():
            n += edges.paint(inner=half, outer=half + edges.width.getValue(), side=["both", "left", "right"][side.getValue()], **shared)
        text = f"Bodentextur an {len(splines)} Spline(s) gemalt: {n} Texel geändert"
        print(text)
        info.setValue(text)

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Malen", run, primary=True)


main()
