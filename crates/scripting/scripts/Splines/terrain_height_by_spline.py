# Name: Terrain Height by Spline
# Description: Bringt das Gelände entlang der ausgewählten Splines auf deren Höhe, mit weichem Übergang
#
# Fasst setTerrainHeightBySpline (GIANTS), Spline Height Panel und METools „Set Terrain Height Interpolated“ zusammen.
# Jeder Geländepunkt richtet sich nach dem nächsten Punkt der Splines: keine Löcher und Stufen in engen Kurven.

import betterGE as ge
import betterGE_tools as tools


def main():
    win = ge.Window("Gelände an Spline", width=440, height=330)
    g = win.group("Streifen")
    width = g.number("Breite (m)", 6, min=0, max=500, tooltip="So breit liegt das Gelände ganz auf Splinehöhe")
    falloff = g.number("Übergang je Seite (m)", 8, min=0, max=500, tooltip="Läuft weich ins vorhandene Gelände aus, auch an den Enden der Spline")
    offset = g.number("Höhenversatz (m)", 0, min=-500, max=500, tooltip="Gelände relativ zur Spline, z. B. −0,05 unter einer Straße")
    limit = g.choice("Wirkung", ["Anheben und absenken", "Nur anheben", "Nur absenken"], 0)
    info = win.label("Wirkt auf die ausgewählten Splines")

    def run():
        splines = tools.usable_splines()
        if not splines:
            info.setValue("Keine passende Spline ausgewählt")
            return
        n = ge.shapeTerrainAlongSpline(splines, width.getValue(), falloff.getValue(), offset=offset.getValue(),
                                       limit=[None, "raise", "lower"][limit.getValue()])
        text = f"Gelände an {len(splines)} Spline(s) angepasst: {n} Punkt(e) geändert"
        print(text)
        info.setValue(text)

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Anpassen", run, primary=True)


main()
