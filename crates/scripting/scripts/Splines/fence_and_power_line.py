# Name: Fence and Power Line
# Description: Places posts along splines and spans fence panels, boards or wires between them
#
# Behavior based on the GE script Fence_Power_Placement:
# - Posts stand upright and face along the spline, at corners they follow the bisector.
# - A panel reaches exactly from post to post: its length is read from the geometry and adjusted.
# - Several wires or boards: give the post one empty child (TransformGroup) per wire at the attachment point.
# Result: group “<spline>_fence” with “posts” and “fields” next to the spline.

import math

import betterGE as ge
import betterGE_tools as tools

MAX_POSTS = 5000


def anchors(post):
    """Local positions of the empty children of a post."""
    empty = [c for c in ge.getChildren(post) if ge.getType(c) == "TransformGroup" and ge.getBoundingBox(c) is None]
    return [tools.position_of(ge.getLocalMatrix(c)) for c in empty]


class Fence(tools.LiveTool):
    TITLE = "Fence and Power Line"
    WIDTH, HEIGHT = 480, 850

    def build(self, win):
        live = self.changed
        g = win.group("Sources")
        self.source(g, "splines", "Splines", tools.selected_splines, "Selected splines, including those in selected groups")
        self.source(g, "posts", "Posts", tools.selected_objects, "One or more posts or poles")
        self.source(g, "fields", "Panels", tools.selected_objects, "Fence panels, boards or wires between two posts")

        g = win.group("Posts")
        self.spacing = g.number("Spacing (m)", 3, min=0.1, max=1000, onChange=live)
        self.fit = g.checkbox("Adjust the spacing so that it fits exactly", True, onChange=live,
                              tooltip="Otherwise the last panel is shorter")
        self.corners = g.checkbox("Post on every spline point", False, onChange=live,
                                  tooltip="So that the fence does not cut corners")
        row = g.row()
        self.start = row.number("Start (m)", 0, min=0, max=100000, onChange=live, tooltip="This part at the start stays empty")
        self.end = row.number("End (m)", 0, min=0, max=100000, onChange=live, tooltip="This part at the end stays empty")
        self.height = g.choice("Height", ["On the terrain", "On the spline"], 0, onChange=live)
        self.lift = g.number("Height offset (m)", 0, min=-100, max=100, onChange=live)

        g = win.group("Panels")
        self.attach = g.choice("Attachment", ["Empty children of the post", "Fixed height on the post"], 0, onChange=live,
                               tooltip="One panel per empty TransformGroup below the post; without such children the fixed height applies")
        self.attach_height = g.number("Height on the post (m)", 0, min=-100, max=100, onChange=live)
        self.slope = g.choice("On slopes", ["Tilt", "Horizontal (steps)"], 0, onChange=live)
        self.forward = g.choice("Long axis", ["Z", "X"], 0, onChange=live, tooltip="This axis of posts and panels points along the spline")
        self.own_length = g.checkbox("Set the panel length", False, onChange=live,
                                     tooltip="For panels without readable geometry. The panel then starts at its pivot")
        self.length = g.number("Panel length (m)", 3, min=0.01, max=1000, onChange=live)

        g = win.group("Random")
        row = g.row()
        self.r_posts = row.checkbox("Shuffle posts", False, onChange=live)
        self.r_fields = row.checkbox("Shuffle panels", False, onChange=live)
        self.r_tilt = g.number("Tilt posts (± °)", 0, min=0, max=45, decimals=1, onChange=live)
        self.seed = tools.seed_row(g, live)

    def first_sources(self):
        """When opening, the first selected object is the post and the others are panels."""
        chosen = tools.selected_objects()
        return {"splines": tools.selected_splines(), "posts": chosen[:1], "fields": chosen[1:]}

    def enable(self):
        self.attach_height.setEnabled(self.attach.getValue() == 1 or not self.attached())
        self.length.setEnabled(self.own_length.getValue())

    def attached(self):
        posts = tools.alive(self.sources.get("posts", []))
        return bool(posts) and all(anchors(p) for p in posts)

    def stations(self, spline):
        """Distances of the posts from the start and whether the fence closes."""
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
        # The last post of a closed fence is the first one
        return out if ring else out + [end], ring

    def update(self):
        splines, posts, fields = (self.sources[k] for k in ("splines", "posts", "fields"))
        if not splines or not posts:
            self.preview.clear()
            return "Select splines and posts and click “From selection” for each"
        spans = {}
        for f in fields:
            spans[f] = self.extent(f)
            if spans[f] is None:
                self.preview.clear()
                return f"“{ge.getName(f)}” has no readable geometry: set the panel length"
        points = {p: anchors(p) for p in posts}
        if self.attach.getValue() == 1 or not all(points.values()):
            points = {p: None for p in posts}
        groups, outside, n_posts, n_fields = [], 0, 0, 0
        for index, spline in enumerate(splines):
            stations, ring = self.stations(spline)
            if len(stations) > MAX_POSTS:
                self.preview.clear()
                return f"More than {MAX_POSTS} posts: increase the spacing"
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
        text = f"Preview: {n_posts} post(s), {n_fields} panel(s)"
        if outside:
            text += f", {outside} post(s) outside the terrain skipped"
        return text

    def applied(self, _):
        return "{} post(s) and {} panel(s) created.".format(*self.counts)

    def chain(self, index, spline, stations, ring, posts):
        """Per post (source, world matrix) or `None` outside the terrain."""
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
        """World positions where the panels of a post begin."""
        source, m = post
        if points[source] is None:
            up = tools.normalize(tools.axis(m, 1))
            return [tools.add(tools.position_of(m), up, self.attach_height.getValue())]
        return [tools.transform(m, p) for p in points[source]]

    def extent(self, field):
        """(start, length) along the long axis without its own scale, and the scale of the panel."""
        scale = tools.axis_scale(ge.getWorldMatrix(field))
        if self.own_length.getValue():
            return 0.0, self.length.getValue(), scale
        box, i = ge.getBoundingBox(field), 0 if self.forward.getValue() == 1 else 2
        if box is None or box[1][i] - box[0][i] < 1e-3:
            return None
        return box[0][i], box[1][i] - box[0][i], scale

    def span(self, a, b, extent):
        """World matrix of a panel that reaches exactly from `a` to `b`."""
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
