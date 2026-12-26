# Name: Array Tool
# Description: Duplicates the selection like Blender's array modifier: offset, rotation/scale per step, terrain
#
# Further development of the GE script “Array.lua” (Max), based on Blender's array modifier:
# - Fixed count or “Fit length” (as many copies as fit into the length).
# - Constant offset in meters and relative offset in object sizes (bounding box), both can be combined.
# - Space “Local” = axes of the object (like the old script), “World” = world axes.
# - Rotation and scale per step: step i is the step matrix repeated i times,
#   offset · rotation · scale (like Blender's object offset). With rotation this creates arcs and circles.
# - “Place on terrain” puts every copy at the terrain height (optionally with the distance of the original).
# - “Collect in a group” puts the copies into a TransformGroup “<name>_array”.
# Live preview: every change rebuilds the array immediately, even while dragging a number field (the whole drag
# is one undo step). “Apply” keeps the copies and leaves the window open for the next array;
# “Close” or the X remove a preview that was not applied. Every selected object gets its own array.

import math

import betterGE as ge

TITLE = "Array Tool"
MAX_COPIES = 10000


# ------------------------------------------------------------------ Matrices (4 rows of 4, translation in column 3)

def identity():
    return [[1.0 if r == c else 0.0 for c in range(4)] for r in range(4)]


def mul(a, b):
    return [[sum(a[r][k] * b[k][c] for k in range(4)) for c in range(4)] for r in range(4)]


def translation(x, y, z):
    m = identity()
    m[0][3], m[1][3], m[2][3] = x, y, z
    return m


def scaling(s):
    m = identity()
    m[0][0] = m[1][1] = m[2][2] = s
    return m


def rotation(rx, ry, rz):
    """Rz · Ry · Rx in degrees (rotation order of the GE)."""
    def rot(axis, deg):
        c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
        m = identity()
        i, j = [(1, 2), (2, 0), (0, 1)][axis]
        m[i][i], m[i][j], m[j][i], m[j][j] = c, -s, s, c
        return m
    return mul(rot(2, rz), mul(rot(1, ry), rot(0, rx)))


def rigid_frame(world, local_axes):
    """Reference frame at the pivot: object axes (without scale) or world axes."""
    f = identity()
    for r in range(3):
        f[r][3] = world[r][3]
    if local_axes:
        for c in range(3):
            length = math.sqrt(sum(world[r][c] ** 2 for r in range(3))) or 1.0
            for r in range(3):
                f[r][c] = world[r][c] / length
    return f


def rigid_inverse(f):
    inv = identity()
    for r in range(3):
        for c in range(3):
            inv[r][c] = f[c][r]
    for r in range(3):
        inv[r][3] = -sum(inv[r][k] * f[k][3] for k in range(3))
    return inv


def axis_scale(world):
    return [math.sqrt(sum(world[r][c] ** 2 for r in range(3))) for c in range(3)]


# ------------------------------------------------------------------ Array

def top_level(nodes):
    chosen = set(nodes)
    out = []
    for n in ge.sortByHierarchy(nodes):
        p = ge.getParent(n)
        while p is not None and p not in chosen:
            p = ge.getParent(p)
        if p is None:
            out.append(n)
    return out


class Settings:
    def __init__(self, w):
        self.fit_length = w["mode"].getValue() == 1
        self.count = int(w["count"].getValue())
        self.length = w["length"].getValue()
        self.local = w["space"].getValue() == 0
        self.const = [v.getValue() for v in w["const"]] if w["use_const"].getValue() else [0.0, 0.0, 0.0]
        self.rel = [v.getValue() for v in w["rel"]] if w["use_rel"].getValue() else [0.0, 0.0, 0.0]
        self.rot = [v.getValue() for v in w["rot"]]
        self.scale = w["scale"].getValue()
        self.terrain = w["terrain"].getValue()
        self.keep_height = w["keep_height"].getValue()
        self.group = w["group"].getValue()


def offset_of(node, s, world):
    """Offset per step in the reference frame (meters)."""
    off = list(s.const)
    if any(s.rel):
        box = ge.getBoundingBox(node)
        if box is None:
            print(f"“{ge.getName(node)}” has no geometry: the relative offset is 0")
        else:
            scale = axis_scale(world)
            for i in range(3):
                off[i] += s.rel[i] * (box[1][i] - box[0][i]) * scale[i]
    return off


def plan(node, s):
    """World matrices of the copies of a node (without the original)."""
    world = ge.getWorldMatrix(node)
    off = offset_of(node, s, world)
    if s.fit_length:
        step_len = math.sqrt(sum(v * v for v in off))
        if step_len < 1e-6:
            return []
        count = int(math.floor(s.length / step_len + 1e-6)) + 1
    else:
        count = s.count
    count = min(count, MAX_COPIES + 1)

    frame = rigid_frame(world, s.local)
    to_frame = mul(rigid_inverse(frame), world)
    step = mul(translation(*off), mul(rotation(*s.rot), scaling(s.scale)))

    height_offset = 0.0
    if s.terrain and s.keep_height:
        h = ge.getTerrainHeight(world[0][3], world[2][3])
        height_offset = world[1][3] - h if h is not None else 0.0

    out = []
    acc = identity()
    for _ in range(1, count):
        acc = mul(acc, step)
        m = mul(frame, mul(acc, to_frame))
        if s.terrain:
            h = ge.getTerrainHeight(m[0][3], m[2][3])
            if h is not None:
                m[1][3] = h + height_offset
        out.append(m)
    return out


def build(sources, plans, group, created):
    """Creates the copies of all sources; new top-level nodes go into `created`. Returns the copies per source."""
    items = [(n, p, ge.getName(n) + "_array" if group and p else None) for n, p in zip(sources, plans)]
    out = []
    for copies, container in ge.duplicateManyTo(items):
        created.extend([container] if container is not None else copies)
        out.append(copies)
    return out


def main():
    # Closing with the X removes the preview (cancel is defined further below).
    win = ge.Window(TITLE, width=470, height=720, onClose=lambda: cancel())
    # created: all nodes ever created for the current preview (ids are never reused; an undo can bring back
    # older previews, which must also disappear on the next rebuild).
    # copies/signature: current preview, so that pure position changes (dragging) only move instead of recreating.
    state = {"sources": [], "created": [], "copies": [], "signature": None}
    w = {}

    def clear():
        ge.delete([n for n in state["created"] if ge.isNode(n)])
        state["copies"], state["signature"] = [], None

    def regenerate():
        sources = [n for n in state["sources"] if ge.isNode(n)]
        if not sources:
            clear()
            w["info"].setValue("No source: select objects and click “Use selection”")
            return
        s = Settings(w)
        if s.terrain and not ge.hasTerrain():
            print("No terrain loaded: “Place on terrain” is ignored")
            s.terrain = False
        plans = [plan(n, s) for n in sources]
        signature = (tuple(sources), tuple(len(p) for p in plans), s.group)
        current = state["copies"]
        if signature == state["signature"] and all(ge.isNode(c) for cs in current for c in cs):
            ge.setWorldMatrices([c for cs in current for c in cs], [m for matrices in plans for m in matrices])
        else:
            clear()
            state["copies"] = build(sources, plans, s.group, state["created"])
            state["signature"] = signature
        ge.setSelection(sources)
        total = sum(len(p) for p in plans)
        w["info"].setValue(f"Preview: {total} copies")

    def changed(_=None):
        fit = w["mode"].getValue() == 1
        w["length"].setEnabled(fit)
        w["count"].setEnabled(not fit)
        w["keep_height"].setEnabled(w["terrain"].getValue())
        for v in w["const"]:
            v.setEnabled(w["use_const"].getValue())
        for v in w["rel"]:
            v.setEnabled(w["use_rel"].getValue())
        w["refresh"].setEnabled(not w["live"].getValue())
        if w["live"].getValue():
            regenerate()

    def show_sources():
        sources = state["sources"]
        names = ", ".join(ge.getName(n) for n in sources[:3])
        if len(sources) > 3:
            names += f" (+{len(sources) - 3})"
        w["source"].setValue("Source: " + (names or "–"))

    def take_selection():
        clear()
        state["sources"] = top_level(ge.getSelected())
        show_sources()
        if state["sources"]:
            changed()
        else:
            w["info"].setValue("No objects selected")

    def apply():
        if not w["live"].getValue() or state["signature"] is None:
            regenerate()
        n = sum(len(cs) for cs in state["copies"] if cs)
        # The copies now belong to the scene; the window stays open for the next array.
        state.update(sources=[], created=[], copies=[], signature=None)
        show_sources()
        print(f"Array applied: {n} copies")
        w["info"].setValue(f"{n} copies applied. For a new array select objects and click “Use selection”.")

    def cancel():
        clear()

    def cancel_and_close():
        clear()
        state["created"] = []
        win.close()

    row = win.row()
    w["source"] = row.label("Source: –")
    row.button("Use selection", take_selection, width=150, tooltip="Use the selected objects as the source")

    g = win.group("Count")
    w["mode"] = g.choice("Mode", ["Fixed count", "Fit length"], 0, onChange=changed)
    w["count"] = g.number("Count (with original)", 5, min=1, max=MAX_COPIES + 1, decimals=0, onChange=changed)
    w["length"] = g.number("Length (m)", 20, min=0, max=100000, decimals=2, onChange=changed)

    g = win.group("Offset per step")
    w["space"] = g.choice("Space", ["Local (object axes)", "World"], 0, onChange=changed)
    w["use_const"] = g.checkbox("Constant offset (m)", False, onChange=changed)
    row = g.row()
    w["const"] = [row.number(a, 0, decimals=3, onChange=changed) for a in "XYZ"]
    w["use_rel"] = g.checkbox("Relative offset (× object size)", True, onChange=changed)
    row = g.row()
    w["rel"] = [row.number(a, v, decimals=3, onChange=changed) for a, v in zip("XYZ", (1, 0, 0))]

    g = win.group("Rotation and scale per step")
    row = g.row()
    w["rot"] = [row.number(a + " °", 0, min=-360, max=360, decimals=2, onChange=changed) for a in "XYZ"]
    w["scale"] = g.number("Scale", 1, min=0.01, max=100, decimals=3, onChange=changed)

    g = win.group("Placement")
    w["terrain"] = g.checkbox("Place on terrain", False, onChange=changed)
    w["keep_height"] = g.checkbox("Keep the distance of the original to the terrain", False, onChange=changed)
    w["group"] = g.checkbox("Collect in a group", False, onChange=changed)

    w["info"] = win.label("")

    bar = win.footer()
    w["live"] = bar.checkbox("Live preview", True, onChange=changed,
                             tooltip="Every change, even while dragging, rebuilds the array immediately")
    bar.button("Close", cancel_and_close, tooltip="Remove the preview and close the window")
    w["refresh"] = bar.button("Refresh", regenerate, tooltip="Rebuild the preview (without live preview)")
    bar.button("Apply", apply, primary=True, tooltip="Keep the copies; the window stays open for the next array")
    w["refresh"].setEnabled(False)

    take_selection()


main()
