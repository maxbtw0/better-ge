# Name: Simplify Spline
# Description: Removes surplus points of old splines without visibly changing their course, with live preview
#
# Replaces “Convert Spline” in the Map Toolkit (Utils). Name, position and user attributes are kept.

import betterGE as ge
import betterGE_tools as tools


class SimplifySpline(tools.LiveTool):
    TITLE = "Simplify Spline"
    WIDTH, HEIGHT = 440, 320
    PREVIEW = tools.SplineEdits

    def build(self, win):
        live = self.changed
        g = win.group("Source")
        self.source(g, "splines", "Splines", tools.selected_splines, "Selected splines, including those in selected groups")
        g = win.group("Result")
        self.tolerance = g.number("Deviation (m)", 0.05, min=0.001, max=20, decimals=3, onChange=live,
                                  tooltip="The new course may deviate from the old one by at most this much. More deviation, fewer points")
        self.kind = g.choice("Type", ["Unchanged", "Curve", "Straight segments"], 0, onChange=live)

    def update(self):
        splines = self.sources["splines"]
        self.preview.begin(splines)
        if not splines:
            return "Select splines and click “From selection”"
        before, after, error, roads = ge.simplifySplines(splines, self.tolerance.getValue(), [None, False, True][self.kind.getValue()])
        self.preview.end()
        text = f"Preview: {after} instead of {before} point(s), deviation at most {error:.3f} m"
        if roads:
            text += f". {roads} road(s) of the Road Toolkit skipped"
        return text

    def applied(self, n):
        return f"{n} spline(s) simplified."


SimplifySpline()
