# Name: Fence and Power Line
# Description: Setzt Pfosten entlang von Splines und spannt Zaunfelder, Bretter oder Drähte dazwischen
#
# Verhalten angelehnt an das GE-Skript Fence_Power_Placement:
# - Pfosten stehen aufrecht und zeigen in Laufrichtung, an Ecken in die Winkelhalbierende.
# - Ein Feld reicht genau von Pfosten zu Pfosten: Seine Länge wird aus der Geometrie gelesen und angepasst.
# - Mehrere Drähte oder Bretter: Der Pfosten bekommt je Draht ein leeres Kind (TransformGroup) an der Befestigung.
# Ergebnis: Gruppe „<Spline>_fence“ mit „posts“ und „fields“ neben der Spline.

import math

import betterGE as ge
import betterGE_tools as tools

MAX_POSTS = 5000


def anchors(post):
    """Weltunabhängige Positionen der leeren Kinder eines Pfostens."""
    empty = [c for c in ge.getChildren(post) if ge.getType(c) == "TransformGroup" and ge.getBoundingBox(c) is None]
    return [tools.position_of(ge.getLocalMatrix(c)) for c in empty]


class Fence(tools.LiveTool):
    TITLE = "Zaun und Stromleitung"
    WIDTH, HEIGHT = 480, 850

    def build(self, win):
        live = self.changed
        g = win.group("Quellen")
        self.source(g, "splines", "Splines", tools.selected_splines, "Ausgewählte Splines, auch aus ausgewählten Gruppen")
        self.source(g, "posts", "Pfosten", tools.selected_objects, "Ein oder mehrere Pfosten bzw. Masten")
        self.source(g, "fields", "Felder", tools.selected_objects, "Zaunfelder, Bretter oder Drähte zwischen zwei Pfosten")

        g = win.group("Pfosten")
        self.spacing = g.number("Abstand (m)", 3, min=0.1, max=1000, onChange=live)
        self.fit = g.checkbox("Abstand anpassen, damit er genau aufgeht", True, onChange=live,
                              tooltip="Sonst ist das letzte Feld kürzer")
        self.corners = g.checkbox("Pfosten auf jeden Spline-Punkt", False, onChange=live,
                                  tooltip="Damit der Zaun Ecken nicht abschneidet")
        row = g.row()
        self.start = row.number("Anfang (m)", 0, min=0, max=100000, onChange=live, tooltip="Dieses Stück am Anfang bleibt frei")
        self.end = row.number("Ende (m)", 0, min=0, max=100000, onChange=live, tooltip="Dieses Stück am Ende bleibt frei")
        self.height = g.choice("Höhe", ["Auf dem Terrain", "Auf der Spline"], 0, onChange=live)
        self.lift = g.number("Höhenversatz (m)", 0, min=-100, max=100, onChange=live)

        g = win.group("Felder")
        self.attach = g.choice("Befestigung", ["Leere Kinder des Pfostens", "Feste Höhe am Pfosten"], 0, onChange=live,
                               tooltip="Ein Feld je leerer TransformGroup unter dem Pfosten; ohne solche Kinder gilt die feste Höhe")
        self.attach_height = g.number("Höhe am Pfosten (m)", 0, min=-100, max=100, onChange=live)
        self.slope = g.choice("Am Hang", ["Neigen", "Waagerecht (Stufen)"], 0, onChange=live)
        self.forward = g.choice("Längsachse", ["Z", "X"], 0, onChange=live, tooltip="Diese Achse von Pfosten und Feldern zeigt entlang der Spline")
        self.own_length = g.checkbox("Feldlänge vorgeben", False, onChange=live,
                                     tooltip="Für Felder ohne lesbare Geometrie. Das Feld beginnt dann an seinem Pivot")
        self.length = g.number("Feldlänge (m)", 3, min=0.01, max=1000, onChange=live)

        g = win.group("Zufall")
        row = g.row()
        self.r_posts = row.checkbox("Pfosten mischen", False, onChange=live)
        self.r_fields = row.checkbox("Felder mischen", False, onChange=live)
        self.r_tilt = g.number("Pfosten neigen (± °)", 0, min=0, max=45, decimals=1, onChange=live)
        self.seed = tools.seed_row(g, live)

    def first_sources(self):
        """Beim Öffnen ist das erste ausgewählte Objekt der Pfosten, die übrigen sind Felder."""
        chosen = tools.selected_objects()
        return {"splines": tools.selected_splines(), "posts": chosen[:1], "fields": chosen[1:]}

    def enable(self):
        self.attach_height.setEnabled(self.attach.getValue() == 1 or not self.attached())
        self.length.setEnabled(self.own_length.getValue())

    def attached(self):
        posts = tools.alive(self.sources.get("posts", []))
        return bool(posts) and all(anchors(p) for p in posts)

    def stations(self, spline):
        """Abstände der Pfosten vom Anfang und ob sich der Zaun schließt."""
        total = ge.getSplineLength(spline)
        start, end = self.start.getValue(), total - self.end.getValue()
        if end - start < 1e-3:
            return [], False
        ring = ge.isSplineClosed(spline) and end - start >= total - 1e-3
        fixed = [start, end]
        if self.corners.getValue():
            fixed += [d for d in ge.getSplinePointDistances(spline) if start + 0.05 < d < end - 0.05]
        fixed.sort()
        step, out = self.spacing.getValue(), []
        for a, b in zip(fixed, fixed[1:]):
            if self.fit.getValue():
                n = max(round((b - a) / step), 1)
                out += [a + (b - a) * i / n for i in range(n)]
            else:
                out += [a + step * i for i in range(math.ceil((b - a) / step - 1e-3))]
        # Der letzte Pfosten eines geschlossenen Zauns ist der erste
        return out if ring else out + [end], ring

    def update(self):
        splines, posts, fields = (self.sources[k] for k in ("splines", "posts", "fields"))
        if not splines or not posts:
            self.preview.clear()
            return "Splines und Pfosten auswählen und jeweils „Aus Auswahl“ klicken"
        spans = {}
        for f in fields:
            spans[f] = self.extent(f)
            if spans[f] is None:
                self.preview.clear()
                return f"„{ge.getName(f)}“ hat keine lesbare Geometrie: Feldlänge vorgeben"
        points = {p: anchors(p) for p in posts}
        if self.attach.getValue() == 1 or not all(points.values()):
            points = {p: None for p in posts}
        groups, outside, n_posts, n_fields = [], 0, 0, 0
        for index, spline in enumerate(splines):
            stations, ring = self.stations(spline)
            if len(stations) > MAX_POSTS:
                self.preview.clear()
                return f"Mehr als {MAX_POSTS} Pfosten: Abstand vergrößern"
            chain, missing = self.chain(index, spline, stations, ring, posts)
            outside += missing
            post_copies, field_copies = {}, {}
            for post in chain:
                if post:
                    post_copies.setdefault(post[0], []).append(post[1])
                    n_posts += 1
            for i, (a, b) in enumerate(zip(chain, chain[1:] + (chain[:1] if ring else []))):
                if not (a and b and fields):
                    continue
                for k, (p, q) in enumerate(zip(self.mounts(a, points), self.mounts(b, points))):
                    rng = tools.dice(int(self.seed.getValue()), index, "field", i, k)
                    f = fields[int(rng.random() * len(fields))] if self.r_fields.getValue() else fields[i % len(fields)]
                    m = self.span(p, q, spans[f])
                    if m:
                        field_copies.setdefault(f, []).append(m)
                        n_fields += 1
            if post_copies:
                top = len(groups)
                groups.append((ge.getName(spline) + "_fence", tools.tidy_parent(spline), {}))
                groups.append(("posts", ("group", top), post_copies))
                if field_copies:
                    groups.append(("fields", ("group", top), field_copies))
        self.preview.show_copies(groups)
        self.counts = (n_posts, n_fields)
        text = f"Vorschau: {n_posts} Pfosten, {n_fields} Feld(er)"
        if outside:
            text += f", {outside} Pfosten außerhalb des Terrains ausgelassen"
        return text

    def applied(self, _):
        return "{} Pfosten und {} Feld(er) angelegt.".format(*self.counts)

    def chain(self, index, spline, stations, ring, posts):
        """Je Pfosten (Quelle, Weltmatrix) oder `None` außerhalb des Terrains."""
        where = [p for p, _ in ge.sampleSplineAt(spline, stations)]
        directions = [d for _, d in ge.sampleSplineAt(spline, stations)]
        terrain = self.height.getValue() == 0 and ge.hasTerrain()
        out, missing, n = [], 0, len(where)
        for i, p in enumerate(where):
            before = where[i - 1] if i or ring else None
            after = where[(i + 1) % n] if i + 1 < n or ring else None
            parts = [tools.normalize(tools.flat(tools.sub(b, a)), (0, 0, 0)) for a, b in ((before, p), (p, after)) if a and b]
            ahead = parts[0] if len(parts) == 1 else tools.add(*parts) if parts else directions[i]
            if tools.length(tools.flat(ahead)) < 1e-3:
                ahead = directions[i]
            y = p[1]
            if terrain:
                y = ge.getTerrainHeight(p[0], p[2])
                if y is None:
                    out.append(None)
                    missing += 1
                    continue
            rng = tools.dice(int(self.seed.getValue()), index, "post", i)
            which = rng.random()
            post = posts[int(which * len(posts))] if self.r_posts.getValue() else posts[i % len(posts)]
            axes = tools.axes_along(tools.flat(ahead), self.forward.getValue() == 1)
            for about in (0, 2):
                axes = tools.turned(axes, (rng.random() * 2 - 1) * self.r_tilt.getValue(), about)
            scale = tools.axis_scale(ge.getWorldMatrix(post))
            out.append((post, tools.matrix((p[0], y + self.lift.getValue(), p[2]), *tools.scaled(axes, scale))))
        return out, missing

    def mounts(self, post, points):
        """Weltpositionen, an denen die Felder eines Pfostens beginnen."""
        source, m = post
        if points[source] is None:
            up = tools.normalize(tools.axis(m, 1))
            return [tools.add(tools.position_of(m), up, self.attach_height.getValue())]
        return [tools.transform(m, p) for p in points[source]]

    def extent(self, field):
        """(Anfang, Länge) entlang der Längsachse ohne eigene Skalierung und die Skalierung des Felds."""
        scale = tools.axis_scale(ge.getWorldMatrix(field))
        if self.own_length.getValue():
            return 0.0, self.length.getValue(), scale
        box, i = ge.getBoundingBox(field), 0 if self.forward.getValue() == 1 else 2
        if box is None or box[1][i] - box[0][i] < 1e-3:
            return None
        return box[0][i], box[1][i] - box[0][i], scale

    def span(self, a, b, extent):
        """Weltmatrix eines Felds, das genau von `a` bis `b` reicht."""
        if self.slope.getValue() == 1:
            b = (b[0], a[1], b[2])
        way = tools.sub(b, a)
        distance = tools.length(way)
        if distance < 1e-3:
            return None
        begin, size, scale = extent
        x = self.forward.getValue() == 1
        axes = tools.axes_along(way, x)
        factors = list(scale)
        factors[0 if x else 2] = distance / size
        return tools.matrix(tools.add(a, tools.normalize(way), -begin * distance / size), *tools.scaled(axes, factors))


Fence()
