# Name: Place Objects along Spline
# Description: Places objects along splines: spacing, rows, randomness, terrain height, with live preview
#
# Behavior based on the GE scripts splinePlacementPanelCombined and METools “Place Objects Along Spline”:
# - Splines and objects are selected together or one after the other, without a required folder structure.
# - Distribution by spacing, by count or object to object (each one takes up its own length).
# - All random values depend only on the seed: the preview is exactly what gets applied.
# The copies go into one group “<spline>_objects” per spline, next to the spline.

import math

import betterGE as ge
import betterGE_tools as tools

MAX_COPIES = 10000


class PlaceObjects(tools.LiveTool):
    TITLE = "Place Objects along Spline"
    WIDTH, HEIGHT = 480, 860

    def build(self, win):
        live = self.changed
        g = win.group("Sources")
        self.source(g, "splines", "Splines", tools.selected_splines, "Selected splines, including those in selected groups")
        self.source(g, "objects", "Objects", tools.selected_objects, "Selected objects, placed in this order")
        self.children = g.checkbox("Use the children of groups individually", False, onChange=live,
                                   tooltip="Treats a group as a collection of different objects instead of one object")

        g = win.group("Distribution")
        self.mode = g.choice("Mode", ["Spacing", "Count", "Object to object"], 0, onChange=live,
                             tooltip="Object to object: each object takes up its own length")
        row = g.row()
        self.spacing = row.number("Spacing (m)", 10, min=0, max=10000, onChange=live,
                                  tooltip="With “Object to object”, the gap between two objects")
        self.count = row.number("Count per row", 10, min=1, max=MAX_COPIES, decimals=0, onChange=live)
        self.fit = g.checkbox("Adjust the spacing so that it fits exactly", False, onChange=live,
                              tooltip="Also puts an object on the end")
        row = g.row()
        self.start = row.number("Start (m)", 0, min=0, max=100000, onChange=live, tooltip="This part at the start stays empty")
        self.end = row.number("End (m)", 0, min=0, max=100000, onChange=live, tooltip="This part at the end stays empty")

        g = win.group("Position and alignment")
        self.rows = g.choice("Rows", ["One", "Both sides", "Alternating"], 0, onChange=live)
        self.height = g.choice("Height", ["On the terrain", "On the spline"], 0, onChange=live)
        row = g.row()
        self.offset = row.number("Side offset (m)", 0, min=-1000, max=1000, onChange=live, tooltip="To the right, negative to the left")
        self.lift = row.number("Height offset (m)", 0, min=-1000, max=1000, onChange=live)
        self.follow = g.choice("Direction", ["Z axis follows the spline", "X axis follows the spline", "Rotation of the object"], 0,
                               onChange=live)
        self.turn = g.number("Extra rotation (°)", 0, min=-360, max=360, decimals=1, onChange=live)
        self.upright = g.checkbox("Stay upright", True, onChange=live, tooltip="Otherwise the object tilts with the spline")
        self.mirror = g.checkbox("Turn the left row around", True, onChange=live, tooltip="Both rows face the spline the same way")

        g = win.group("Random")
        self.order = g.choice("Order", ["In sequence", "Random"], 0, onChange=live)
        row = g.row()
        self.r_spacing = row.number("Spacing (%)", 0, min=0, max=100, decimals=0, onChange=live)
        self.r_offset = row.number("Offset (± m)", 0, min=0, max=1000, onChange=live, tooltip="Across and along the spline")
        row = g.row()
        self.r_turn = row.number("Rotation (± °)", 0, min=0, max=180, decimals=0, onChange=live)
        self.r_low = row.number("Size from", 1, min=0.01, max=100, onChange=live)
        self.r_high = row.number("to", 1, min=0.01, max=100, onChange=live)
        self.seed = tools.seed_row(g, live)

    def enable(self):
        mode, follow = self.mode.getValue(), self.follow.getValue()
        self.spacing.setEnabled(mode != 1)
        self.fit.setEnabled(mode == 0)
        self.count.setEnabled(mode == 1)
        self.r_spacing.setEnabled(mode != 2)
        self.mirror.setEnabled(self.rows.getValue() != 0)
        self.upright.setEnabled(follow != 2)

    # --- Distribution

    def objects(self):
        out = []
        for n in self.sources["objects"]:
            inner = ge.getChildren(n) if self.children.getValue() and ge.getType(n) == "TransformGroup" else []
            out.extend(c for c in inner if not tools.is_spline(c))
            if not inner:
                out.append(n)
        return out

    def distances(self, span, closed):
        """Even distances from the start and the step size."""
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
                # An object already stands on the start of a closed spline
                n = math.ceil(span / step - 1e-4) if closed else math.floor(span / step + 1e-4) + 1
        return [i * step for i in range(min(n, MAX_COPIES + 1))], step

    def row(self, spline, side, objects, info):
        """[(source, distance from the start, size, random generator)] of a row."""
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

    # --- Preview

    def update(self):
        splines, objects = self.sources["splines"], self.objects()
        if not splines or not objects:
            self.preview.clear()
            return "Select splines and objects and click “From selection”"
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
                return "“Object to object” needs objects with visible geometry"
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
            return f"More than {MAX_COPIES} objects: increase the spacing"
        n = self.preview.show_copies([g for g in groups if g[2]])
        text = f"Preview: {n} object(s) on {len(splines)} spline(s)"
        if outside:
            text += f", {outside} outside the terrain skipped"
        if terrain and not on_terrain:
            text += ", no terrain loaded: using the spline height"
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
            # Rotate around the world axis so that tilted objects keep their tilt
            x, y, z = tools.turned(((1, 0, 0), (0, 1, 0), (0, 0, 1)), yaw)
            turn = tools.matrix((0, 0, 0), x, y, z)
            axes = [tools.transform(turn, tools.axis(world, i)) for i in range(3)]
            return tools.matrix(p, *tools.scaled(axes, [size] * 3))
        axes = tools.axes_along(ahead if self.upright.getValue() else d, follow == 1)
        return tools.matrix(p, *tools.scaled(tools.turned(axes, yaw), [s * size for s in tools.axis_scale(world)]))


PlaceObjects()
