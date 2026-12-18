# Name: Export i3d Mapping
# Description: Erzeugt <i3dMapping id=… node=…/>-Einträge (Fahrzeug-/Placeable-XML) für Objekt, Auswahl oder Szene
#
# Nachbau des GIANTS-Editor-Skripts exportI3dMappingUI.lua (nilBrain) mit derselben Oberfläche: Textfeld,
# darunter „Aktives Objekt“ / „Auswahl“ und „Alle exportieren“.
#
# Indexpfade wie im Spiel: "<Index auf oberster Ebene>>" gefolgt von den Kindindizes, getrennt durch "|",
# z. B. "0>2|1". Abweichungen vom GE-Skript (dort Fehler):
# - Oberste Ebene mit zweistelligem Index (≥ 10) ergab einen kaputten Pfad ("1>|3" statt "12>3").
# - „Aktives Objekt“ nummerierte die Kinder des Objekts so, als lägen sie auf oberster Ebene; hier haben sie
#   ihren echten Pfad.
# - Sortiert wird nach Baumreihenfolge statt als Text ("0>10" kam vor "0>2").
# - Namen werden für XML maskiert (&, <, ").
# Wie im GE wird ein Name nur einmal übernommen; doppelte Namen werden gemeldet (ab 20 nur noch gezählt).

import betterGE as ge

TITLE = "i3d-Mapping exportieren"
WIDTH = 800


def xml_attr(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace('"', "&quot;")


def path_of(node):
    """Indexpfad von der obersten Ebene bis zum Node, z. B. [0, 2, 1]."""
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
    """(node, pfad) für node und alle Nachkommen in Baumreihenfolge."""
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
        self.entries = []  # (id, pfad)
        self.names = set()
        self.skipped = 0

    def add(self, node, path):
        name = ge.getName(node)
        if not name or name in self.names:
            self.skipped += 1
            if self.skipped <= MAX_WARNINGS:
                if name:
                    print(f"Name „{name}“ existiert bereits! Bitte Node {format_path(path)} umbenennen")
                else:
                    print(f"Node {format_path(path)} hat keinen Namen und wird übersprungen")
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
        print("Bitte ein Objekt auswählen!")
        return None
    m = Mapping()
    for node, path in subtree(selection[0], path_of(selection[0])):
        m.add(node, path)
    return m


def selected():
    selection = ge.getSelected()
    if not selection:
        print("Bitte ein Objekt auswählen!")
        return None
    m = Mapping()
    for node in selection:  # Auswahlreihenfolge wie im GE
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
    win = ge.Window(TITLE, width=WIDTH)
    text = win.textArea("", readOnly=True, width=WIDTH, height=600)
    row = win.row()
    wrap = None

    def handle(collect):
        m = collect()
        if m is None:
            return
        text.setValue(m.text(wrap.getValue()))
        if m.skipped > MAX_WARNINGS:
            print(f"… und {m.skipped - MAX_WARNINGS} weitere übersprungene Node(s)")
        print(f"{len(m.entries)} Mapping(s) erzeugt")

    row.button("Aktives Objekt", lambda: handle(active_object), width=WIDTH * 0.5,
               tooltip="Erstes ausgewähltes Objekt und alle seine Kinder")
    row.button("Auswahl", lambda: handle(selected), width=WIDTH * 0.5, tooltip="Nur die ausgewählten Objekte")
    bottom = win.row()
    bottom.button("Alle exportieren", lambda: handle(export_all), width=250, height=30,
                  tooltip="Alle Nodes der Szene")
    bottom.button("Kopieren", lambda: ge.setClipboard(text.getValue()), height=30,
                  tooltip="Inhalt des Textfelds in die Zwischenablage")
    wrap = bottom.checkbox("Mit <i3dMappings>-Klammer", False)


main()
