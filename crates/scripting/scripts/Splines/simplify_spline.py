# Name: Simplify Spline
# Description: Entfernt überzählige Punkte alter Splines, ohne den Verlauf sichtbar zu ändern, mit Live-Vorschau
#
# Ersetzt „Convert Spline“ im Map Toolkit (Utils). Name, Lage und Benutzerattribute bleiben erhalten.

import betterGE as ge
import betterGE_tools as tools


class SimplifySpline(tools.LiveTool):
    TITLE = "Spline vereinfachen"
    WIDTH, HEIGHT = 440, 320
    PREVIEW = tools.SplineEdits

    def build(self, win):
        live = self.changed
        g = win.group("Quelle")
        self.source(g, "splines", "Splines", tools.selected_splines, "Ausgewählte Splines, auch aus ausgewählten Gruppen")
        g = win.group("Ergebnis")
        self.tolerance = g.number("Abweichung (m)", 0.05, min=0.001, max=20, decimals=3, onChange=live,
                                  tooltip="So weit darf der neue Verlauf höchstens vom alten abweichen. Mehr Abweichung, weniger Punkte")
        self.kind = g.choice("Art", ["Wie bisher", "Kurve", "Gerade Strecken"], 0, onChange=live)

    def update(self):
        splines = self.sources["splines"]
        self.preview.begin(splines)
        if not splines:
            return "Splines auswählen und „Aus Auswahl“ klicken"
        before, after, error, roads = ge.simplifySplines(splines, self.tolerance.getValue(), [None, False, True][self.kind.getValue()])
        self.preview.end()
        text = f"Vorschau: {after} statt {before} Punkt(e), Abweichung höchstens {error:.3f} m".replace(".", ",")
        if roads:
            text += f". {roads} Straße(n) des Road Toolkit übergangen"
        return text

    def applied(self, n):
        return f"{n} Spline(s) vereinfacht."


SimplifySpline()
