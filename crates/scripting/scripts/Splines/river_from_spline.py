# Name: River from Spline
# Description: Legt entlang der ausgewählten Splines einen Fluss mit Strömung, Wassersimulation und Spiegelbild an, mit Live-Vorschau
#
# Ersetzt SplineToRiver. Der Fluss gehört zu seiner Spline: Nach dem Verschieben von Punkten das Fenster öffnen und
# anwenden, dann liegt er wieder darauf. Das Flussbett formt „Terrain Height by Spline“.

import betterGE as ge
import betterGE_tools as tools

WATER = ["River", "Pond", "Creek"]


class Rivers:
    """Vorschau der Flüsse; stellt beim Verwerfen den vorherigen Fluss wieder her oder entfernt den neuen."""

    def __init__(self):
        self.before = {}
        self.nodes = []

    def show(self, splines, settings):
        for n in [n for n in self.before if n not in splines]:
            self.restore(n)
        self.nodes = []
        for n in splines:
            if n not in self.before:
                self.before[n] = ge.getRiver(n)
            self.nodes.append(ge.setRiver(n, settings))
        return len(self.nodes)

    def restore(self, n):
        old = self.before.pop(n)
        if ge.isNode(n):
            if old:
                ge.setRiver(n, old)
            else:
                ge.deleteRiver(n)

    def clear(self):
        for n in list(self.before):
            self.restore(n)
        self.nodes = []

    def keep(self):
        self.before, self.nodes = {}, []


class RiverFromSpline(tools.LiveTool):
    TITLE = "Fluss aus Spline"
    WIDTH, HEIGHT = 460, 640
    PREVIEW = Rivers

    def build(self, win):
        live = self.changed
        g = win.group("Quelle")
        self.source(g, "splines", "Splines", self.find, "Ausgewählte Splines. Hat die erste schon einen Fluss, erscheinen dessen Einstellungen")
        g = win.group("Fläche")
        self.width = g.number("Breite (m)", 10, min=0.1, max=500, onChange=live)
        self.step = g.number("Querschnitt alle (m)", 2, min=0.25, max=50, onChange=live,
                             tooltip="Kleiner folgt engen Kurven genauer und braucht mehr Dreiecke")
        g = win.group("Wasserspiegel")
        self.height = g.choice("Höhe", ["Wie die Spline", "Über dem Gelände"], 0, onChange=live,
                               tooltip="Über dem Gelände: folgt dem Flussbett unter der Spline")
        self.offset = g.number("Höhenversatz (m)", 0, min=-100, max=100, onChange=live, tooltip="Über dem Gelände: die Wassertiefe in der Flussmitte")
        self.smoothing = g.number("Glätten über (m)", 30, min=0, max=1000, onChange=live, tooltip="Damit das Wasser nicht jeder Unebenheit im Flussbett folgt")
        g = win.group("Wasser")
        self.water = g.choice("Art", ["Fluss (tief)", "Teich (flach)", "Bach (klar)"], 0, onChange=live, tooltip="Trübung und Tiefe wie die Gewässer von mapUS")
        self.flow = g.checkbox("Strömung", True, onChange=live, tooltip="Ohne Strömung nur Wellen wie auf einem See")
        self.speed = g.number("Geschwindigkeit (m/s)", 0.5, min=0, max=20, onChange=live)
        self.waves = g.number("Wellengröße (m)", 4, min=0.1, max=100, onChange=live)
        self.reverse = g.checkbox("Gegen die Laufrichtung der Spline", False, onChange=live)

    def find(self):
        splines = tools.selected_splines()
        old = ge.getRiver(splines[0]) if splines else None
        if old:
            self.width.setValue(old["width"])
            self.step.setValue(old["step"])
            self.height.setValue(int(old["on_terrain"]))
            self.offset.setValue(old["offset"])
            self.smoothing.setValue(old["smoothing"])
            self.water.setValue(WATER.index(old["water"]))
            self.flow.setValue(old["flow"])
            self.speed.setValue(old["speed"])
            self.waves.setValue(old["waves"])
            self.reverse.setValue(old["reverse"])
        return splines

    def enable(self):
        self.smoothing.setEnabled(self.height.getValue() == 1)
        for w in (self.speed, self.waves, self.reverse):
            w.setEnabled(self.flow.getValue())

    def update(self):
        splines = self.sources["splines"]
        if not splines:
            self.preview.clear()
            return "Splines auswählen und „Aus Auswahl“ klicken"
        n = self.preview.show(splines, {
            "width": self.width.getValue(), "step": self.step.getValue(), "on_terrain": self.height.getValue() == 1,
            "offset": self.offset.getValue(), "smoothing": self.smoothing.getValue(), "water": WATER[self.water.getValue()],
            "flow": self.flow.getValue(), "speed": self.speed.getValue(), "waves": self.waves.getValue(), "reverse": self.reverse.getValue()})
        length = sum(ge.getSplineLength(s) for s in splines)
        return f"Vorschau: {n} Fluss/Flüsse, {length:.0f} m" if n > 1 else f"Vorschau: Fluss, {length:.0f} m"

    def applied(self, n):
        return f"{n} Fluss/Flüsse angelegt." if n > 1 else "Fluss angelegt."


RiverFromSpline()
