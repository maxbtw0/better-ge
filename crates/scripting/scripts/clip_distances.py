# Name: Clip Distances
# Description: Sets fixed clip distances for the selection or finds and corrects values that are too high
#
# Top: fixed value for the selection, optionally including children. Bottom: search for values that are too high,
# a rebuild of GIANTS Editor scripts/map/checkClipDistances.lua (Marius Hofmann). Instead of the variables at the top
# of the Lua script there is a window:
# - Factor (BOUNDING_BOX_DIAMETER_TO_CD_FACTOR, default 55): expected clip distance = diameter of the
#   bounding sphere × factor, rounded up to 10 m (at least 10 m). Example: 3 m diameter → 170 m.
# - “Check” is the dry run, “Adjust” sets the clip distance of the reported shapes (UPDATE_CLIP_DISTANCES).
# - “Log ignored nodes” corresponds to LOG_IGNORED_NODES.
# - “Selection only” checks only the selected subtrees (commented out in the Lua script).
# - The result is shown in the window instead of checkClipDistancesLog.txt; “Select found” selects the shapes.
#
# Checked as in the GE: visible shapes (own visibility) with a mesh, without minClipDistance, not in a
# LOD group, not nonRenderable. Terrain subtrees are skipped. Difference [hypothesis]: the GE reads the
# bounding sphere with getShapeBoundingSphere; here it is the sphere from the .i3d.shapes, scaled by the largest
# axis scale of the object.

import math

import betterGE as ge
import betterGE_tools as tools

TITLE = "Clip Distances"


def round_to_step(value, step):
    return max(math.ceil(value / step) * step, step)


def name_path(node):
    names = []
    while node is not None:
        names.append(ge.getName(node))
        node = ge.getParent(node)
    return "/".join(reversed(names))


def in_lod_group(node):
    parent = ge.getParent(node)
    while parent is not None:
        if ge.getAttribute(parent, "lodDistance"):
            return True
        parent = ge.getParent(parent)
    return False


def ignore_reason(node):
    """None = will be checked, otherwise the reason for skipping."""
    if ge.getType(node) != "Shape":
        return ge.getType(node)
    kind = ge.getShapeType(node)
    if kind != "mesh":
        return kind or "without geometry"
    if ge.getCombinedClipDistance(node)[1] != 0:
        return "minClipDistance"
    if in_lod_group(node):
        return "LOD"
    if ge.getAttribute(node, "nonRenderable") == "true":
        return "nonRenderable"
    return None


def check(roots, factor, log_ignored):
    """List (node, new clip distance) and log lines."""
    found, lines = [], []
    stack = list(reversed(roots))
    while stack:
        node = stack.pop()
        if ge.getType(node) == "TerrainTransformGroup":
            continue
        if ge.getVisibility(node):
            reason = ignore_reason(node)
            if reason is None:
                sphere = ge.getBoundingSphere(node)
                radius = sphere[3] if sphere else 0.0
                expected = round_to_step(radius * 2 * factor, 10)
                combined = ge.getCombinedClipDistance(node)[0]
                if combined > expected + 1:
                    line = (f"CD {combined:.0f} -> {expected:.0f} '{name_path(node)}' ({ge.getIndexPath(node)}) "
                            f"BB radius {radius:f}")
                    found.append((node, expected))
                    lines.append(line)
            elif log_ignored:
                lines.append(f"ignoring node '{name_path(node)}' ({ge.getIndexPath(node)}) [{reason}]")
        stack.extend(reversed(ge.getChildren(node)))
    return found, lines


def set_fixed(distance, children):
    """Fixed value for the selection; returns the message."""
    nodes = ge.getSelected()
    if not nodes:
        return "Please select at least one object."
    if children:
        nodes = [c for n in tools.top_level(nodes) for c in tools.subtree(n)]
    changed = 0
    for node in nodes:
        before = ge.getAttribute(node, "clipDistance")
        ge.setClipDistance(node, distance)
        changed += ge.getAttribute(node, "clipDistance") != before
    return f"Clip distance {distance:g} m: {changed} of {len(nodes)} node(s) changed"


def main():
    win = ge.Window(TITLE, width=900, height=620)
    row = win.group("Set a fixed value").row()
    dist = row.number("Clip distance (m)", 600, min=0, max=1000000, decimals=1,
                      tooltip="1000000 is the default and removes the attribute")
    children = row.checkbox("Also for all children", True)
    row.button("Set on selection", lambda: report(set_fixed(dist.getValue(), children.getValue())))
    opts = win.group("Find clip distances that are too high").row()
    factor = opts.number("Factor", 55, min=1, max=10000, decimals=1,
                         tooltip="Expected clip distance = bounding sphere diameter × factor (rounded up to 10 m)")
    only_sel = opts.checkbox("Selection only", False, tooltip="Check only the selected objects including children")
    log_ignored = opts.checkbox("Log ignored nodes", False)
    info = win.label("“Check” changes nothing, “Adjust” sets the suggested values")
    text = win.textArea("", readOnly=True)  # fills the window
    last = []

    def report(message):
        info.setValue(message)
        print(message)

    def run(update):
        roots = ge.sortByHierarchy(ge.getSelected()) if only_sel.getValue() else ge.getRootNodes()
        if not roots:
            report("Nothing to check (no selection).")
            return
        found, lines = check(roots, factor.getValue(), log_ignored.getValue())
        last[:] = [n for n, _ in found]
        if update:
            for node, cd in found:
                ge.setClipDistance(node, cd)
        text.setValue("\n".join(lines))
        report(f"{len(found)} clip distance(s) adjusted." if update else f"{len(found)} shape(s) with a clip distance that is too high.")

    def select_found():
        nodes = [n for n in last if ge.isNode(n)]
        ge.setSelection(nodes)
        report(f"{len(nodes)} shape(s) selected")

    bar = win.footer()
    bar.button("Close", win.close)
    bar.button("Copy", lambda: ge.setClipboard(text.getValue()))
    bar.button("Select found", select_found)
    bar.button("Check", lambda: run(False), tooltip="Dry run, changes nothing")
    bar.button("Adjust", lambda: run(True), primary=True, tooltip="Set the clip distances of the found shapes")


main()
