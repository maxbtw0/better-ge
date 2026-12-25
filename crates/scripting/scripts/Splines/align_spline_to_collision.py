# Name: Align Spline to Collision
# Description: Legt die Punkte der ausgewählten Splines auf Straßen, Gelände oder Gebäude darunter, mit Live-Vorschau
#
# Wie „Align Spline to Collision“ im Map Toolkit (Utils), z. B. für Verkehrs-Splines, die in der Straße stecken oder
# darüber schweben. Nur die Höhe ändert sich.

import betterGE as ge
import betterGE_tools as tools

TARGETS = [
    ("Gelände und Straßen", ["TERRAIN", "ROAD"]),
    ("Nur Straßen", ["ROAD"]),
    ("Nur Gelände", ["TERRAIN"]),
    ("Gelände, Straßen, Gebäude, Objekte", ["TERRAIN", "ROAD", "BUILDING", "STATIC_OBJECT"]),
]


class AlignSpline(tools.LiveTool):
    TITLE = "Spline an Kollision ausrichten"
    WIDTH, HEIGHT = 460, 430
    PREVIEW = tools.SplineEdits

    def build(self, win):
        live = self.changed
        g = win.group("Quelle")
        self.source(g, "splines", "Splines", tools.selected_splines, "Ausgewählte Splines, auch aus ausgewählten Gruppen")
        g = win.group("Kollision")
        self.target = g.choice("Ausrichten an", [t[0] for t in TARGETS], 0, onChange=live,
                               tooltip="Welche Kollisionsgruppen zählen. Modelle ohne Kollision werden nicht gefunden")
        self.up = g.number("Suche nach oben (m)", 1.7, min=0, max=500, onChange=live,
                           tooltip="Klein halten, damit eine Spline unter einer Brücke nicht auf die Brücke springt")
        self.down = g.number("Suche nach unten (m)", 5, min=0, max=500, onChange=live)
        g = win.group("Höhe")
        self.offset = g.number("Abstand (m)", 0.01, min=-10, max=10, decimals=3, onChange=live, tooltip="Höhe der Spline über der Kollision")
        self.threshold = g.number("Toleranz (m)", 0.1, min=0, max=10, decimals=3, onChange=live,
                                  tooltip="Punkte, die höchstens so weit danebenliegen, bleiben unverändert")

    def update(self):
        splines = self.sources["splines"]
        self.preview.begin(splines)
        if not splines:
            return "Splines auswählen und „Aus Auswahl“ klicken"
        points, moved, missed = ge.alignSplinesToCollision(
            splines, TARGETS[self.target.getValue()][1], offset=self.offset.getValue(),
            threshold=self.threshold.getValue(), up=self.up.getValue(), down=self.down.getValue())
        self.preview.end()
        text = f"Vorschau: {moved} von {points} Punkt(en) verschoben"
        if missed:
            text += f", {missed} ohne Kollision im Suchbereich"
        return text

    def applied(self, n):
        return f"{n} Spline(s) ausgerichtet."


AlignSpline()
