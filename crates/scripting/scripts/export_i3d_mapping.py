# Name: Export i3d Mapping
# Description: Creates <i3dMapping id=… node=…/> entries (vehicle/placeable XML) for an object, the selection or the scene
#
# Rebuild of the GIANTS Editor script exportI3dMappingUI.lua (nilBrain) with the same functions: text field and
# “Active object” / “Selection” / “Export all”, in the style of the Better GE dialogs (buttons in the footer).
#
# Index paths as in the game: "<index at the top level>>" followed by the child indices, separated by "|",
# e.g. "0>2|1". Differences to the GE script (bugs there):
# - A top level with a two-digit index (≥ 10) produced a broken path ("1>|3" instead of "12>3").
# - “Active object” numbered the children of the object as if they were at the top level; here they have
#   their real path.
# - Sorted by tree order instead of as text ("0>10" came before "0>2").
# - Names are escaped for XML (&, <, ").
# As in the GE, a name is used only once; duplicate names are reported (only counted from 20 on).

import betterGE as ge

TITLE = "Export i3d Mapping"


def xml_attr(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace('"', "&quot;")


def path_of(node):
    """Index path from the top level to the node, e.g. [0, 2, 1]."""
    path = []
    while node is not None:
        parent = ge.getParent(node)
        siblings = ge.getRootNodes() if parent is None else ge.getChildren(parent)
        path.append(siblings.index(node))
        node = parent
    return path[::-1]


def format_path(path):
    return f"{path[0]}>" + "|".join(str(i) for i in path[1:])


def subtree(node, path):
    """(node, path) for node and all descendants in tree order."""
    out = []
    stack = [(node, path)]
    while stack:
        n, p = stack.pop()
        out.append((n, p))
        children = ge.getChildren(n)
        for i in range(len(children) - 1, -1, -1):
            stack.append((children[i], p + [i]))
    return out


MAX_WARNINGS = 20


class Mapping:
    def __init__(self):
        self.entries = []  # (id, path)
        self.names = set()
        self.skipped = 0

    def add(self, node, path):
        name = ge.getName(node)
        if not name or name in self.names:
            self.skipped += 1
            if self.skipped <= MAX_WARNINGS:
                if name:
                    print(f"The name “{name}” already exists! Please rename node {format_path(path)}")
                else:
                    print(f"Node {format_path(path)} has no name and is skipped")
            return
        self.names.add(name)
        self.entries.append((name, path))

    def text(self, wrap):
        lines = [f'\t\t<i3dMapping id="{xml_attr(name)}" node="{format_path(path)}"/>' for name, path in self.entries]
        if wrap:
            lines = ["\t<i3dMappings>"] + lines + ["\t</i3dMappings>"]
        return "\n".join(lines)


def active_object():
    selection = ge.getSelected()
    if not selection:
        print("Please select an object!")
        return None
    m = Mapping()
    for node, path in subtree(selection[0], path_of(selection[0])):
        m.add(node, path)
    return m


def selected():
    selection = ge.getSelected()
    if not selection:
        print("Please select an object!")
        return None
    m = Mapping()
    for node in selection:  # selection order as in the GE
        m.add(node, path_of(node))
    return m


def export_all():
    m = Mapping()
    entries = []
    for i, root in enumerate(ge.getRootNodes()):
        entries.extend(subtree(root, [i]))
    for node, path in entries:
        m.add(node, path)
    return m


def main():
    win = ge.Window(TITLE, width=800, height=600)
    text = win.textArea("", readOnly=True)  # fills the window
    bar = win.footer()
    wrap = bar.checkbox("With <i3dMappings> wrapper", False)

    def handle(collect):
        m = collect()
        if m is None:
            return
        text.setValue(m.text(wrap.getValue()))
        if m.skipped > MAX_WARNINGS:
            print(f"… and {m.skipped - MAX_WARNINGS} more skipped node(s)")
        print(f"{len(m.entries)} mapping(s) created")

    bar.button("Copy", lambda: ge.setClipboard(text.getValue()), tooltip="Copies the content of the text field to the clipboard")
    bar.button("Active object", lambda: handle(active_object), tooltip="First selected object and all its children")
    bar.button("Selection", lambda: handle(selected), tooltip="Only the selected objects")
    bar.button("Export all", lambda: handle(export_all), primary=True, tooltip="All nodes of the scene")

main()
