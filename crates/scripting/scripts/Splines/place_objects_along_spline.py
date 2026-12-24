# Name: Place Objects along Spline
# Description: Setzt Objekte entlang von Splines: Abstand, Reihen, Zufall, Terrainhöhe, mit Live-Vorschau
#
# Verhalten angelehnt an die GE-Skripte splinePlacementPanelCombined und METools „Place Objects Along Spline“:
# - Ausgewählt werden Splines und Objekte zusammen oder nacheinander, ohne vorgegebene Ordnerstruktur.
# - Verteilung nach Abstand, nach Anzahl oder Objekt an Objekt (jedes belegt seine eigene Länge).
# - Alle Zufallswerte hängen nur vom Startwert ab: Die Vorschau ist genau das, was angewendet wird.
# Die Kopien landen je Spline in einer Gruppe „<Spline>_objects“ neben der Spline.

import math

import betterGE as ge
import betterGE_tools as tools

MAX_COPIES = 10000


class PlaceObjects(tools.LiveTool):
    TITLE = "Objekte entlang Spline"
    WIDTH, HEIGHT = 480, 860

    def build(self, win):
        live = self.changed
        g = win.group("Quellen")
        self.source(g, "splines", "Splines", tools.selected_splines, "Ausgewählte Splines, auch aus ausgewählten Gruppen")
        self.source(g, "objects", "Objekte", tools.selected_objects, "Ausgewählte Objekte, in dieser Reihenfolge gesetzt")
        self.children = g.checkbox("Kinder von Gruppen einzeln verwenden", False, onChange=live,
                                   tooltip="Eine Gruppe als Sammlung verschiedener Objekte statt als ein Objekt")

        g = win.group("Verteilung")
        self.mode = g.choice("Modus", ["Abstand", "Anzahl", "Objekt an Objekt"], 0, onChange=live,
                             tooltip="Objekt an Objekt: Jedes Objekt belegt seine eigene Länge")
        row = g.row()
        self.spacing = row.number("Abstand (m)", 10, min=0, max=10000, onChange=live,
                                  tooltip="Bei „Objekt an Objekt“ die Lücke zwischen zwei Objekten")
        self.count = row.number("Anzahl je Reihe", 10, min=1, max=MAX_COPIES, decimals=0, onChange=live)
        self.fit = g.checkbox("Abstand anpassen, damit er genau aufgeht", False, onChange=live,
                              tooltip="Setzt auch auf das Ende ein Objekt")
        row = g.row()
        self.start = row.number("Anfang (m)", 0, min=0, max=100000, onChange=live, tooltip="Dieses Stück am Anfang bleibt frei")
        self.end = row.number("Ende (m)", 0, min=0, max=100000, onChange=live, tooltip="Dieses Stück am Ende bleibt frei")

        g = win.group("Lage und Ausrichtung")
        self.rows = g.choice("Reihen", ["Eine", "Beide Seiten", "Abwechselnd"], 0, onChange=live)
        self.height = g.choice("Höhe", ["Auf dem Terrain", "Auf der Spline"], 0, onChange=live)
        row = g.row()
        self.offset = row.number("Seitenversatz (m)", 0, min=-1000, max=1000, onChange=live, tooltip="Nach rechts, negativ nach links")
        self.lift = row.number("Höhenversatz (m)", 0, min=-1000, max=1000, onChange=live)
        self.follow = g.choice("Richtung", ["Z-Achse folgt der Spline", "X-Achse folgt der Spline", "Drehung des Objekts"], 0,
                               onChange=live)
        self.turn = g.number("Zusätzlich drehen (°)", 0, min=-360, max=360, decimals=1, onChange=live)
        self.upright = g.checkbox("Aufrecht bleiben", True, onChange=live, tooltip="Sonst neigt sich das Objekt mit der Spline")
        self.mirror = g.checkbox("Linke Reihe umdrehen", True, onChange=live, tooltip="Beide Reihen zeigen gleich zur Spline")

        g = win.group("Zufall")
        self.order = g.choice("Reihenfolge", ["Der Reihe nach", "Zufällig"], 0, onChange=live)
        row = g.row()
        self.r_spacing = row.number("Abstand (%)", 0, min=0, max=100, decimals=0, onChange=live)
        self.r_offset = row.number("Versatz (± m)", 0, min=0, max=1000, onChange=live, tooltip="Quer und längs zur Spline")
        row = g.row()
        self.r_turn = row.number("Drehung (± °)", 0, min=0, max=180, decimals=0, onChange=live)
        self.r_low = row.number("Größe von", 1, min=0.01, max=100, onChange=live)
        self.r_high = row.number("bis", 1, min=0.01, max=100, onChange=live)
        self.seed = tools.seed_row(g, live)

    def enable(self):
        mode, follow = self.mode.getValue(), self.follow.getValue()
        self.spacing.setEnabled(mode != 1)
        self.fit.setEnabled(mode == 0)
        self.count.setEnabled(mode == 1)
        self.r_spacing.setEnabled(mode != 2)
        self.mirror.setEnabled(self.rows.getValue() != 0)
        self.upright.setEnabled(follow != 2)

    # --- Verteilung

    def objects(self):
        out = []
        for n in self.sources["objects"]:
            inner = ge.getChildren(n) if self.children.getValue() and ge.getType(n) == "TransformGroup" else []
            out.extend(c for c in inner if not tools.is_spline(c))
            if not inner:
                out.append(n)
        return out

    def distances(self, span, closed):
        """Gleichmäßige Abstände ab dem Anfang und die Schrittweite."""
        if self.mode.getValue() == 1:
            n = int(self.count.getValue())
            step = span / n if closed else span / max(n - 1, 1)
        else:
            step = self.spacing.getValue()
            if step < 0.01:
                return [], 0
            if self.fit.getValue():
                n = max(round(span / step), 1)
                step = span / n
                n += not closed
            else:
                # Auf dem Anfang einer geschlossenen Spline steht schon ein Objekt
                n = math.ceil(span / step - 1e-4) if closed else math.floor(span / step + 1e-4) + 1
        return [i * step for i in range(min(n, MAX_COPIES + 1))], step

    def row(self, spline, side, objects, info):
        """[(Quelle, Abstand vom Anfang, Größe, Zufallsgenerator)] einer Reihe."""
        total = ge.getSplineLength(spline)
        start = self.start.getValue()
        span = total - start - self.end.getValue()
        if span < 0:
            return []
        closed = ge.isSplineClosed(spline) and span >= total - 1e-3
        low, high = sorted((self.r_low.getValue(), self.r_high.getValue()))
        key = (int(self.seed.getValue()), self.sources["splines"].index(spline), side)

        def pick(i):
            rng = tools.dice(*key, i)
            which, size = rng.random(), low + (high - low) * rng.random()
            n = objects[int(which * len(objects))] if self.order.getValue() else objects[i % len(objects)]
            return n, size, rng

        out = []
        if self.mode.getValue() < 2:
            distances, step = self.distances(span, closed)
            for i, d in enumerate(distances):
                n, size, rng = pick(i)
                d += (rng.random() - 0.5) * step * self.r_spacing.getValue() / 100
                out.append((n, start + (d if closed else min(max(d, 0), span)), size, rng))
            return out
        cursor = 0.0
        while len(out) <= MAX_COPIES:
            n, size, rng = pick(len(out))
            low_edge, extent = info[n]
            if extent * size < 0.01:
                return []
            if cursor + extent * size > span + 1e-3:
                break
            out.append((n, start + cursor - low_edge * size, size, rng))
            cursor += extent * size + self.spacing.getValue()
        return out

    # --- Vorschau

    def update(self):
        splines, objects = self.sources["splines"], self.objects()
        if not splines or not objects:
            self.preview.clear()
            return "Splines und Objekte auswählen und „Aus Auswahl“ klicken"
        follow, x_forward = self.follow.getValue(), self.follow.getValue() == 1
        worlds = {n: ge.getWorldMatrix(n) for n in objects}
        extents = {}
        if self.mode.getValue() == 2:
            for n in objects:
                box, i = ge.getBoundingBox(n), 0 if x_forward else 2
                k = tools.axis_scale(worlds[n])[i]
                extents[n] = (box[0][i] * k, (box[1][i] - box[0][i]) * k) if box else (0, 0)
            if not all(e[1] >= 0.01 for e in extents.values()):
                self.preview.clear()
                return "„Objekt an Objekt“ braucht Objekte mit sichtbarer Geometrie"
        terrain = self.height.getValue() == 0
        on_terrain = terrain and ge.hasTerrain()
        sides = [(1,), (1, -1), (0,)][self.rows.getValue()]
        groups, outside, total = [], 0, 0
        for spline in splines:
            copies = {}
            for side in sides:
                row = self.row(spline, side, objects, extents)
                samples = ge.sampleSplineAt(spline, [r[1] for r in row])
                for i, ((n, _, size, rng), (p, d)) in enumerate(zip(row, samples)):
                    hand = side or (1 if i % 2 == 0 else -1)
                    m = self.place(worlds[n], p, d, size, hand, rng, follow)
                    if on_terrain:
                        h = ge.getTerrainHeight(m[0][3], m[2][3])
                        if h is None:
                            outside += 1
                            continue
                        m[1][3] = h
                    m[1][3] += self.lift.getValue()
                    copies.setdefault(n, []).append(m)
                    total += 1
            groups.append((ge.getName(spline) + "_objects", tools.tidy_parent(spline), copies))
        if total > MAX_COPIES:
            self.preview.clear()
            return f"Mehr als {MAX_COPIES} Objekte: Abstand vergrößern"
        n = self.preview.show_copies([g for g in groups if g[2]])
        text = f"Vorschau: {n} Objekt(e) an {len(splines)} Spline(s)"
        if outside:
            text += f", {outside} außerhalb des Terrains ausgelassen"
        if terrain and not on_terrain:
            text += ", kein Terrain geladen: Höhe der Spline"
        return text

    def place(self, world, p, d, size, hand, rng, follow):
        right = tools.right_of(d)
        ahead = tools.normalize(tools.flat(d))
        spread = self.r_offset.getValue()
        p = tools.add(p, right, self.offset.getValue() * hand + (rng.random() * 2 - 1) * spread)
        p = tools.add(p, ahead, (rng.random() * 2 - 1) * spread)
        yaw = self.turn.getValue() + (rng.random() * 2 - 1) * self.r_turn.getValue()
        if hand < 0 and self.rows.getValue() and self.mirror.getValue():
            yaw += 180
        if follow == 2:
            # Um die Weltachse drehen, damit auch gekippte Objekte ihre Neigung behalten
            x, y, z = tools.turned(((1, 0, 0), (0, 1, 0), (0, 0, 1)), yaw)
            turn = tools.matrix((0, 0, 0), x, y, z)
            axes = [tools.transform(turn, tools.axis(world, i)) for i in range(3)]
            return tools.matrix(p, *tools.scaled(axes, [size] * 3))
        axes = tools.axes_along(ahead if self.upright.getValue() else d, follow == 1)
        return tools.matrix(p, *tools.scaled(tools.turned(axes, yaw), [s * size for s in tools.axis_scale(world)]))


PlaceObjects()
