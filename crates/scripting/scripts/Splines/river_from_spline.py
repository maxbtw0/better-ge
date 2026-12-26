# Name: River from Spline
# Description: Creates a river with current, water simulation and reflection along the selected splines, with live preview
#
# Replaces SplineToRiver. The river belongs to its spline: after moving points, open the window and apply,
# then it lies on the spline again. “Terrain Height by Spline” shapes the river bed.

import betterGE as ge
import betterGE_tools as tools

WATER = ["River", "Pond", "Creek"]


class Rivers:
    """Preview of the rivers; discarding it restores the previous river or removes the new one."""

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
    TITLE = "River from Spline"
    WIDTH, HEIGHT = 460, 640
    PREVIEW = Rivers

    def build(self, win):
        live = self.changed
        g = win.group("Source")
        self.source(g, "splines", "Splines", self.find, "Selected splines. If the first one already has a river, its settings are shown")
        g = win.group("Surface")
        self.width = g.number("Width (m)", 10, min=0.1, max=500, onChange=live)
        self.step = g.number("Cross section every (m)", 2, min=0.25, max=50, onChange=live,
                             tooltip="Smaller values follow tight curves more closely and need more triangles")
        g = win.group("Water level")
        self.height = g.choice("Height", ["Same as the spline", "Above the terrain"], 0, onChange=live,
                               tooltip="Above the terrain: follows the river bed below the spline")
        self.offset = g.number("Height offset (m)", 0, min=-100, max=100, onChange=live, tooltip="Above the terrain: the water depth in the middle of the river")
        self.smoothing = g.number("Smooth over (m)", 30, min=0, max=1000, onChange=live, tooltip="So that the water does not follow every bump in the river bed")
        g = win.group("Water")
        self.water = g.choice("Type", ["River (deep)", "Pond (shallow)", "Creek (clear)"], 0, onChange=live, tooltip="Murkiness and depth like the waters of mapUS")
        self.flow = g.checkbox("Current", True, onChange=live, tooltip="Without a current there are only waves, as on a lake")
        self.speed = g.number("Speed (m/s)", 0.5, min=0, max=20, onChange=live)
        self.waves = g.number("Wave size (m)", 4, min=0.1, max=100, onChange=live)
        self.reverse = g.checkbox("Against the direction of the spline", False, onChange=live)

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
            return "Select splines and click “From selection”"
        n = self.preview.show(splines, {
            "width": self.width.getValue(), "step": self.step.getValue(), "on_terrain": self.height.getValue() == 1,
            "offset": self.offset.getValue(), "smoothing": self.smoothing.getValue(), "water": WATER[self.water.getValue()],
            "flow": self.flow.getValue(), "speed": self.speed.getValue(), "waves": self.waves.getValue(), "reverse": self.reverse.getValue()})
        length = sum(ge.getSplineLength(s) for s in splines)
        return f"Preview: {n} rivers, {length:.0f} m" if n > 1 else f"Preview: river, {length:.0f} m"

    def applied(self, n):
        return f"{n} rivers created." if n > 1 else "River created."


RiverFromSpline()
