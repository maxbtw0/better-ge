# Building blocks of the included scripts, usable in your own scripts with `import betterGE_tools as tools`.
#
# - Vectors and matrices (4 rows of 4, translation in column 3) in world space
# - Selection: `selected_splines()`, `selected_objects()`, `names(nodes)`
# - `Preview`: preview made of copies or splines that is only moved when nothing but positions change
# - `LiveTool`: window with live preview and the usual footer
# - `SplineEdits`: preview for tools that change existing splines
# - `LayerPicker`: choice of info layer, channel group and value

import math
import random

import betterGE as ge


# ------------------------------------------------------------------ Vectors and matrices

UP = (0.0, 1.0, 0.0)


def add(a, b, k=1.0):
    """a + b · k"""
    return (a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k)


def sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def length(a):
    return math.sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2])


def normalize(a, fallback=(0.0, 0.0, 1.0)):
    n = length(a)
    return (a[0] / n, a[1] / n, a[2] / n) if n > 1e-6 else fallback


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def flat(a):
    """Horizontal part."""
    return (a[0], 0.0, a[2])


def right_of(direction):
    """To the right of the direction, horizontal."""
    d = normalize(flat(direction))
    return (-d[2], 0.0, d[0])


def matrix(position, x, y, z):
    """World matrix from position and axes."""
    return [[x[0], y[0], z[0], position[0]], [x[1], y[1], z[1], position[1]], [x[2], y[2], z[2], position[2]],
            [0.0, 0.0, 0.0, 1.0]]


def position_of(m):
    return (m[0][3], m[1][3], m[2][3])


def axis(m, i):
    return (m[0][i], m[1][i], m[2][i])


def axis_scale(m):
    return [length(axis(m, i)) for i in range(3)]


def transform(m, p):
    return tuple(m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3] for r in range(3))


def turned(axes, degrees, about=1):
    """Axes (x, y, z) rotated around their own axis `about`."""
    if not degrees:
        return axes
    c, s = math.cos(math.radians(degrees)), math.sin(math.radians(degrees))
    out = list(axes)
    i, j = [(1, 2), (2, 0), (0, 1)][about]
    out[i] = tuple(axes[i][k] * c + axes[j][k] * s for k in range(3))
    out[j] = tuple(axes[j][k] * c - axes[i][k] * s for k in range(3))
    return tuple(out)


def axes_along(direction, x_forward=False):
    """Axes of an object whose Z axis (or X axis) points in `direction` and which stands as upright as possible."""
    f = normalize(direction)
    side = cross(UP, f)
    side = normalize(side, (1.0, 0.0, 0.0))
    if x_forward:
        z = (-side[0], -side[1], -side[2])
        return (f, cross(z, f), z)
    return (side, cross(f, side), f)


def scaled(axes, factors):
    return tuple(tuple(v * k for v in a) for a, k in zip(axes, factors))


def dice(*key):
    """Random generator that always returns the same values for the same key."""
    return random.Random("|".join(str(k) for k in key))


# ------------------------------------------------------------------ Selection

def is_spline(node):
    return ge.getShapeType(node) == "spline"


def subtree(node):
    out, stack = [], [node]
    while stack:
        n = stack.pop()
        out.append(n)
        stack.extend(reversed(ge.getChildren(n)))
    return out


def top_level(nodes):
    """Without nodes whose parent is also included, in tree order."""
    chosen, out = set(nodes), []
    for n in ge.sortByHierarchy(nodes):
        p = ge.getParent(n)
        while p is not None and p not in chosen:
            p = ge.getParent(p)
        if p is None:
            out.append(n)
    return out


def selected_splines(deep=True):
    """Selected splines, with `deep` also those in selected groups."""
    nodes = [c for n in top_level(ge.getSelected()) for c in subtree(n)] if deep else ge.getSelected()
    return [n for n in nodes if is_spline(n) and ge.getSplineLength(n) > 1e-3]


def selected_objects():
    """Selected objects except splines and terrain, in selection order."""
    top = set(top_level([n for n in ge.getSelected() if not is_spline(n) and ge.getType(n) != "TerrainTransformGroup"]))
    return [n for n in ge.getSelected() if n in top]


def alive(nodes):
    return [n for n in nodes if ge.isNode(n)]


def names(nodes, limit=3):
    text = ", ".join(ge.getName(n) for n in nodes[:limit])
    return text + (f" (+{len(nodes) - limit})" if len(nodes) > limit else "") or "–"


def tidy_parent(node):
    """Parent for new objects next to `node`: the closest one without uneven scale (`None` = scene).
    Below an unevenly scaled parent, rotated objects could only be saved distorted."""
    p = ge.getParent(node)
    while p is not None:
        s = axis_scale(ge.getWorldMatrix(p))
        if min(s) > 1e-6 and max(s) - min(s) < 1e-3 * max(s):
            return p
        p = ge.getParent(p)
    return None


# ------------------------------------------------------------------ Splines and terrain

def ground(x, z):
    """Terrain height or `None` (outside or no terrain)."""
    return ge.getTerrainHeight(x, z) if ge.hasTerrain() else None


def touches_terrain(spline, margin=0.0):
    """Whether a part of the spline lies above the terrain."""
    info = ge.getTerrainInfo()
    half = info["size"] / 2 + margin
    x0, z0 = info["origin"][0], info["origin"][2]
    step = max(ge.getSplineLength(spline) / 5000, 1.0)
    return any(abs(p[0] - x0) <= half and abs(p[2] - z0) <= half for p, _ in ge.sampleSpline(spline, step))


def usable_splines():
    """Selected splines above the terrain for painting tools; reports what does not work."""
    splines = selected_splines()
    if not splines:
        print("No spline selected.")
        return []
    if not has_terrain():
        print("The map has no terrain.")
        return []
    inside = [s for s in splines if touches_terrain(s)]
    if len(inside) < len(splines):
        print(f"{len(splines) - len(inside)} spline(s) lie outside the terrain and are skipped.")
    return inside


def has_terrain():
    try:
        ge.getTerrainInfo()
        return True
    except RuntimeError:
        return False


def ground_textures():
    """Names of the ground textures (empty without terrain)."""
    try:
        return [g[0] for g in ge.getGroundTextures()]
    except RuntimeError:
        return []


def foliage_types():
    return [t for p in ge.getDataPlanes() if p["kind"] == "foliage" for t in p["foliageTypes"]]


def not_on_fields():
    """Condition for `onPlane`: no field ground (empty if the map has none)."""
    for p in ge.getDataPlanes():
        if p["kind"] == "detail" and any(g["name"] == "GroundType" for g in p["groups"]):
            return [(p["id"], "GroundType", 0)]
    return []


# ------------------------------------------------------------------ Preview

class Preview:
    """Temporary objects of a tool. If only their position changes, they are moved instead of recreated."""

    def __init__(self):
        # Ids are never reused; an undo can bring back older previews, which must also disappear
        self.created = []
        self.nodes = []
        self.signature = None

    def clear(self):
        ge.delete(alive(self.created))
        self.nodes, self.signature = [], None

    def keep(self):
        """The preview now belongs to the scene."""
        self.created, self.nodes, self.signature = [], [], None

    def reuse(self, signature):
        """Whether the existing objects match `signature`; otherwise they are removed afterwards."""
        if signature == self.signature and self.nodes and all(ge.isNode(n) for n in self.nodes):
            return True
        self.clear()
        self.signature = signature
        return False

    def show_copies(self, groups):
        """`groups`: [(name, parent or ("group", index), {source: [world matrix, …]}), …]. Returns the count."""
        items = [(i, n, ms) for i, (_, _, copies) in enumerate(groups) for n, ms in copies.items() if ms]
        signature = (tuple((g[0], g[1]) for g in groups), tuple((i, n, len(ms)) for i, n, ms in items))
        if self.reuse(signature):
            ge.setWorldMatrices(self.nodes, [m for _, _, ms in items for m in ms])
            return len(self.nodes)
        if not items:
            return 0
        made = []
        for name, parent, _ in groups:
            nested = isinstance(parent, tuple)
            made.append(ge.createTransformGroup(name, made[parent[1]] if nested else parent))
            if not nested:
                self.created.append(made[-1])
        out = ge.duplicateManyTo([(n, ms, made[i]) for i, n, ms in items])
        self.nodes = [c for copies, _ in out for c in copies]
        return len(self.nodes)

    def show_splines(self, splines):
        """`splines`: [(name, parent, points, closed, straight), …]. Returns the count."""
        if self.reuse(tuple((s[0], s[1], s[3], s[4]) for s in splines)):
            for node, s in zip(self.nodes, splines):
                ge.setSplinePoints(node, s[2])
        else:
            for name, parent, points, closed, linear in splines:
                self.nodes.append(ge.createSpline(points, name, parent, closed=closed, linear=linear))
            self.created.extend(self.nodes)
        return len(self.nodes)


# ------------------------------------------------------------------ Window

class LiveTool:
    """Window with sources, live preview and footer. Subclasses create the groups in `build`, show the preview in
    `update` (returns the status text) and switch dependent fields in `enable`."""

    TITLE = ""
    WIDTH, HEIGHT = 470, 600
    PREVIEW = Preview

    def __init__(self):
        self.preview = self.PREVIEW()
        self.sources = {}
        self.labels = {}
        self.win = ge.Window(self.TITLE, width=self.WIDTH, height=self.HEIGHT, onClose=self.preview.clear)
        self.build(self.win)
        self.info = self.win.label("")
        bar = self.win.footer()
        self.live = bar.checkbox("Live preview", True, onChange=self.changed, tooltip="Every change, even while dragging, takes effect immediately")
        bar.button("Close", self.close, tooltip="Remove the preview and close the window")
        self.refresh_button = bar.button("Refresh", self.refresh, tooltip="Rebuild the preview (without live preview)")
        bar.button("Apply", self.apply, primary=True, tooltip="Keep the result; the window stays open for the next round")
        self.take_all()

    # --- Sources

    def source(self, box, key, title, find, tooltip=""):
        """Row with a source and the button that takes it from the selection."""
        row = box.row()
        self.labels[key] = (title, row.label(f"{title}: –"), find)
        self.sources[key] = []
        row.button("From selection", lambda: self.take(key), width=110, tooltip=tooltip)

    def first_sources(self):
        return {key: find() for key, (_, _, find) in self.labels.items()}

    def show_sources(self):
        for key, (title, label, _) in self.labels.items():
            label.setValue(f"{title}: {names(alive(self.sources[key]))}")

    def take(self, key):
        self.preview.clear()
        found = self.labels[key][2]()
        if not found:
            print(f"{self.labels[key][0]}: nothing suitable selected")
        self.sources[key] = found
        self.show_sources()
        self.changed()

    def take_all(self):
        """When opening: take everything the selection offers."""
        self.sources = self.first_sources()
        self.show_sources()
        self.changed()

    # --- Ablauf

    def build(self, win):
        raise NotImplementedError

    def enable(self):
        pass

    def update(self):
        raise NotImplementedError

    def changed(self, _=None):
        self.enable()
        self.refresh_button.setEnabled(not self.live.getValue())
        if self.live.getValue():
            self.refresh()

    def refresh(self):
        self.sources = {k: alive(v) for k, v in self.sources.items()}
        self.show_sources()
        selection = ge.getSelected()
        self.info.setValue(self.update())
        ge.setSelection(alive(selection))

    def apply(self):
        if not self.live.getValue() or not alive(self.preview.nodes):
            self.refresh()
        n = len(self.preview.nodes)
        if not n:
            print("Nothing to apply: " + self.info.getValue())
            return
        self.preview.keep()
        for key in self.sources:
            self.sources[key] = []
        self.show_sources()
        text = self.applied(n)
        print(text)
        self.info.setValue(text + " For the next round, choose the sources again.")

    def applied(self, n):
        return f"{n} object(s) created."

    def close(self):
        self.preview.clear()
        self.win.close()


class SplineEdits:
    """Preview for tools that change existing splines: remembers their state and restores it.
    Counterpart of `Preview` in a `LiveTool`."""

    def __init__(self):
        self.before = {}
        self.shown = {}
        self.nodes = []

    def begin(self, splines):
        """Bring all splines back to their state without the preview. Splines edited by hand in the meantime keep that."""
        for n in list(self.before):
            if not ge.isNode(n):
                del self.before[n]
            elif ge.getSplineState(n) == self.shown.get(n):
                ge.setSplineState(n, self.before[n])
        self.before = {n: ge.getSplineState(n) for n in splines}
        self.shown, self.nodes = {}, []

    def end(self):
        self.shown = {n: ge.getSplineState(n) for n in self.before}
        self.nodes = [n for n in self.before if self.shown[n] != self.before[n]]
        return len(self.nodes)

    def clear(self):
        self.begin([])

    def keep(self):
        self.before, self.shown, self.nodes = {}, {}, []


def seed_row(box, changed=None, value=1):
    """Number field for the seed with a button to roll it."""
    row = box.row()
    seed = row.number("Seed", value, min=0, max=999999, decimals=0, onChange=changed,
                      tooltip="The same seed always gives the same distribution")

    def roll():
        seed.setValue(random.randint(0, 999999))
        if changed:
            changed()

    row.button("Roll again", roll)
    return seed


class LayerPicker:
    """Choice of info layer, channel group and value."""

    ALL = "All channels"

    def __init__(self, box, onChange=None):
        self.changed = lambda: None
        self.planes = [p for p in ge.getDataPlanes() if p["kind"] == "info"]
        row = box.row()
        self.plane_box = row.choice("Info layer", [p["name"] for p in self.planes] or ["–"], onChange=self._plane)
        self.group_box = row.choice("Channel group", [self.ALL], onChange=self._group,
                                    tooltip="Part of the channels with its own meaning, as defined in the map")
        row = box.row()
        self.named = row.choice("Preset", ["–"], onChange=self._named, tooltip="Named values of the channel group")
        self.value_box = row.number("Value", 1, min=0, max=2 ** 31, decimals=0, onChange=self._value)
        self._plane()
        self.changed = onChange or self.changed

    def plane(self):
        return self.planes[self.plane_box.getValue()] if self.planes else None

    def group(self):
        i = self.group_box.getValue()
        return self.plane()["groups"][i - 1] if i else None

    def value(self):
        return int(self.value_box.getValue())

    def key(self):
        """(plane, group) for the `ge` functions."""
        group = self.group()
        return self.plane()["id"], group and group["name"]

    def options(self):
        group = self.group() if self.planes else None
        return group["options"] if group else []

    def channels(self):
        group = self.group()
        return group["channels"] if group else max(self.plane()["channels"], 1)

    def setEnabled(self, on):
        on = on and bool(self.planes)
        self.plane_box.setEnabled(on)
        self.group_box.setEnabled(on and bool(self.plane()["groups"]))
        self.named.setEnabled(on and bool(self.options()))
        self.value_box.setEnabled(on)

    def _plane(self, _=None):
        groups = self.plane()["groups"] if self.planes else []
        self.group_box.setOptions([self.ALL] + [g["name"] for g in groups])
        self.group_box.setValue(1 if groups else 0)
        self._group()

    def _group(self, _=None):
        self.named.setOptions([f"{v} – {n}" for v, n in self.options()] or ["–"])
        if self.planes:
            self.limit = 2 ** self.channels() - 1
        if self.options():
            self.named.setValue(0)
            self._named()
        else:
            self.setEnabled(True)
            self._value()

    def _named(self, _=None):
        if self.options():
            self.value_box.setValue(self.options()[self.named.getValue()][0])
        self.setEnabled(True)
        self.changed()

    def _value(self, _=None):
        if self.planes and self.value() > self.limit:
            self.value_box.setValue(self.limit)
        for i, (v, _) in enumerate(self.options()):
            if v == self.value():
                self.named.setValue(i)
        self.changed()
