# Name: Parallel Spline
# Description: Creates parallel splines next to splines, on the left, right or both sides, with live preview
#
# Like ParallelSplinePanel in the GE, but directly in the scene instead of a separate i3d to import.
# In curves that are too tight, the loops that a simple offset would produce are cut out.

import betterGE as ge
import betterGE_tools as tools


class ParallelSpline(tools.LiveTool):
    TITLE = "Parallel Spline"
    WIDTH, HEIGHT = 440, 520

    def build(self, win):
        live = self.changed
        g = win.group("Source")
        self.source(g, "splines", "Splines", tools.selected_splines, "Selected splines, including those in selected groups")
        g = win.group("Parallel")
        self.side = g.choice("Side", ["Right", "Left", "Both"], 0, onChange=live, tooltip="Along the direction of the spline")
        self.distance = g.number("Distance (m)", 3, min=0.01, max=1000, onChange=live)
        self.count = g.number("Count per side", 1, min=1, max=50, decimals=0, onChange=live, tooltip="Each further one lies the same distance further out")
        self.spacing = g.number("Point spacing (m)", 5, min=0.5, max=100, onChange=live,
                                tooltip="A smaller distance follows tight curves more closely. Straight splines keep their corners")
        self.reverse = g.choice("Direction", ["Same as the source", "Reversed", "Left reversed"], 0, onChange=live)
        g = win.group("Height")
        self.height = g.choice("Height", ["Same as the source", "On the terrain"], 0, onChange=live)
        self.lift = g.number("Height offset (m)", 0, min=-1000, max=1000, onChange=live)

    def update(self):
        splines = self.sources["splines"]
        if not splines:
            self.preview.clear()
            return "Select splines and click “From selection”"
        sides = [(1,), (-1,), (1, -1)][self.side.getValue()]
        terrain = self.height.getValue() == 1 and ge.hasTerrain()
        out, no_room = [], 0
        for s in splines:
            for side in sides:
                for i in range(1, int(self.count.getValue()) + 1):
                    parts = ge.getParallelSplinePoints(s, side * i * self.distance.getValue(), self.spacing.getValue())
                    no_room += not parts
                    for points, closed in parts:
                        points = [self.at_height(p, terrain) for p in points]
                        if self.reverse.getValue() == 1 or self.reverse.getValue() == 2 and side < 0:
                            points.reverse()
                        name = f"{ge.getName(s)}_{'right' if side > 0 else 'left'}{i if self.count.getValue() > 1 else ''}"
                        out.append((name, ge.getParent(s), points, closed, ge.isSplineLinear(s)))
        n = self.preview.show_splines(out)
        text = f"Preview: {n} spline(s)"
        if no_room:
            text += f", {no_room} without room at this distance"
        return text

    def at_height(self, p, terrain):
        h = ge.getTerrainHeight(p[0], p[2]) if terrain else None
        return p[0], (p[1] if h is None else h) + self.lift.getValue(), p[2]

    def applied(self, n):
        return f"{n} spline(s) created."


ParallelSpline()
