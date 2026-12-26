# Name: Align Spline to Collision
# Description: Places the points of the selected splines on the road, terrain or building below, with live preview
#
# Like “Align Spline to Collision” in the Map Toolkit (Utils), e.g. for traffic splines that are stuck in the road or
# float above it. Only the height changes.

import betterGE as ge
import betterGE_tools as tools

TARGETS = [
    ("Terrain and roads", ["TERRAIN", "ROAD"]),
    ("Roads only", ["ROAD"]),
    ("Terrain only", ["TERRAIN"]),
    ("Terrain, roads, buildings, objects", ["TERRAIN", "ROAD", "BUILDING", "STATIC_OBJECT"]),
]


class AlignSpline(tools.LiveTool):
    TITLE = "Align Spline to Collision"
    WIDTH, HEIGHT = 460, 430
    PREVIEW = tools.SplineEdits

    def build(self, win):
        live = self.changed
        g = win.group("Source")
        self.source(g, "splines", "Splines", tools.selected_splines, "Selected splines, including those in selected groups")
        g = win.group("Collision")
        self.target = g.choice("Align to", [t[0] for t in TARGETS], 0, onChange=live,
                               tooltip="Which collision groups count. Models without collision are not found")
        self.up = g.number("Search upwards (m)", 1.7, min=0, max=500, onChange=live,
                           tooltip="Keep it small so that a spline under a bridge does not jump onto the bridge")
        self.down = g.number("Search downwards (m)", 5, min=0, max=500, onChange=live)
        g = win.group("Height")
        self.offset = g.number("Distance (m)", 0.01, min=-10, max=10, decimals=3, onChange=live, tooltip="Height of the spline above the collision")
        self.threshold = g.number("Tolerance (m)", 0.1, min=0, max=10, decimals=3, onChange=live,
                                  tooltip="Points that are off by no more than this stay unchanged")

    def update(self):
        splines = self.sources["splines"]
        self.preview.begin(splines)
        if not splines:
            return "Select splines and click “From selection”"
        points, moved, missed = ge.alignSplinesToCollision(
            splines, TARGETS[self.target.getValue()][1], offset=self.offset.getValue(),
            threshold=self.threshold.getValue(), up=self.up.getValue(), down=self.down.getValue())
        self.preview.end()
        text = f"Preview: {moved} of {points} point(s) moved"
        if missed:
            text += f", {missed} without collision in the search range"
        return text

    def applied(self, n):
        return f"{n} spline(s) aligned."


AlignSpline()
