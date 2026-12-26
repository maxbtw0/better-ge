# Name: Terrain Height by Spline
# Description: Brings the terrain along the selected splines to their height, with a smooth transition
#
# Combines setTerrainHeightBySpline (GIANTS), Spline Height Panel and METools “Set Terrain Height Interpolated”.
# Every terrain point follows the nearest point of the splines: no holes or steps in tight curves.

import betterGE as ge
import betterGE_tools as tools


def main():
    win = ge.Window("Terrain Height by Spline", width=440, height=330)
    g = win.group("Strip")
    width = g.number("Width (m)", 6, min=0, max=500, tooltip="The terrain lies exactly at spline height over this width")
    falloff = g.number("Transition per side (m)", 8, min=0, max=500, tooltip="Blends smoothly into the existing terrain, also at the ends of the spline")
    offset = g.number("Height offset (m)", 0, min=-500, max=500, tooltip="Terrain relative to the spline, e.g. −0.05 below a road")
    limit = g.choice("Effect", ["Raise and lower", "Raise only", "Lower only"], 0)
    info = win.label("Works on the selected splines")

    def run():
        splines = tools.usable_splines()
        if not splines:
            info.setValue("No suitable spline selected")
            return
        n = ge.shapeTerrainAlongSpline(splines, width.getValue(), falloff.getValue(), offset=offset.getValue(),
                                       limit=[None, "raise", "lower"][limit.getValue()])
        text = f"Terrain adjusted on {len(splines)} spline(s): {n} point(s) changed"
        print(text)
        info.setValue(text)

    bar = win.footer()
    bar.button("Close", win.close)
    bar.button("Adjust", run, primary=True)


main()
