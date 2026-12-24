# Name: Parallel Spline
# Description: Legt neben Splines parallele Splines an, links, rechts oder beidseitig, mit Live-Vorschau
#
# Wie ParallelSplinePanel im GE, aber direkt in der Szene statt über eine eigene i3d zum Importieren.
# In zu engen Kurven werden die Schleifen herausgeschnitten, die eine einfache Verschiebung ergäbe.

import betterGE as ge
import betterGE_tools as tools


class ParallelSpline(tools.LiveTool):
    TITLE = "Paralleler Spline"
    WIDTH, HEIGHT = 440, 520

    def build(self, win):
        live = self.changed
        g = win.group("Quelle")
        self.source(g, "splines", "Splines", tools.selected_splines, "Ausgewählte Splines, auch aus ausgewählten Gruppen")
        g = win.group("Parallele")
        self.side = g.choice("Seite", ["Rechts", "Links", "Beide"], 0, onChange=live, tooltip="In Laufrichtung der Spline")
        self.distance = g.number("Abstand (m)", 3, min=0.01, max=1000, onChange=live)
        self.count = g.number("Anzahl je Seite", 1, min=1, max=50, decimals=0, onChange=live, tooltip="Jede weitere liegt noch einmal so weit außen")
        self.spacing = g.number("Punktabstand (m)", 5, min=0.5, max=100, onChange=live,
                                tooltip="Weniger Abstand folgt engen Kurven genauer. Gerade Splines behalten ihre Ecken")
        self.reverse = g.choice("Laufrichtung", ["Wie die Quelle", "Umgekehrt", "Links umgekehrt"], 0, onChange=live)
        g = win.group("Höhe")
        self.height = g.choice("Höhe", ["Wie die Quelle", "Auf dem Terrain"], 0, onChange=live)
        self.lift = g.number("Höhenversatz (m)", 0, min=-1000, max=1000, onChange=live)

    def update(self):
        splines = self.sources["splines"]
        if not splines:
            self.preview.clear()
            return "Splines auswählen und „Aus Auswahl“ klicken"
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
        text = f"Vorschau: {n} Spline(s)"
        if no_room:
            text += f", {no_room} ohne Platz bei diesem Abstand"
        return text

    def at_height(self, p, terrain):
        h = ge.getTerrainHeight(p[0], p[2]) if terrain else None
        return p[0], (p[1] if h is None else h) + self.lift.getValue(), p[2]

    def applied(self, n):
        return f"{n} Spline(s) angelegt."


ParallelSpline()
