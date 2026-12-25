# Name: Clip Distances
# Description: Setzt Clipdistanzen fest für die Auswahl oder sucht und korrigiert zu hohe Werte
#
# Oben: fester Wert für die Auswahl, auf Wunsch samt Kindern. Unten: Suche nach zu hohen Werten, Nachbau von GIANTS Editor scripts/map/checkClipDistances.lua (Marius Hofmann). Statt der Variablen oben im
# Lua-Skript gibt es ein Fenster:
# - Faktor (BOUNDING_BOX_DIAMETER_TO_CD_FACTOR, Standard 55): erwartete Clipdistanz = Durchmesser der
#   Bounding-Sphere × Faktor, auf 10 m aufgerundet (mindestens 10 m). Beispiel: 3 m Durchmesser → 170 m.
# - „Prüfen“ ist der Trockenlauf, „Anpassen“ setzt die Clipdistanz der gemeldeten Shapes (UPDATE_CLIP_DISTANCES).
# - „Ignorierte protokollieren“ entspricht LOG_IGNORED_NODES.
# - „Nur Auswahl“ prüft nur die ausgewählten Teilbäume (im Lua-Skript auskommentiert).
# - Das Ergebnis steht im Fenster statt in checkClipDistancesLog.txt; „Gefundene auswählen“ wählt die Shapes aus.
#
# Geprüft wird wie im GE: sichtbare Shapes (eigene Sichtbarkeit) mit Mesh, ohne minClipDistance, nicht in einer
# LOD-Gruppe, nicht nonRenderable. Terrain-Teilbäume werden übersprungen. Abweichung [Hypothese]: GE liest die
# Bounding-Sphere über getShapeBoundingSphere; hier ist es die Kugel aus der .i3d.shapes, skaliert mit der größten
# Achsenskalierung des Objekts.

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
    """None = wird geprüft, sonst der Grund fürs Überspringen."""
    if ge.getType(node) != "Shape":
        return ge.getType(node)
    kind = ge.getShapeType(node)
    if kind != "mesh":
        return kind or "ohne Geometrie"
    if ge.getCombinedClipDistance(node)[1] != 0:
        return "minClipDistance"
    if in_lod_group(node):
        return "LOD"
    if ge.getAttribute(node, "nonRenderable") == "true":
        return "nonRenderable"
    return None


def check(roots, factor, log_ignored):
    """Liste (node, alte CD, neue CD, Zeile) und Protokollzeilen."""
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
    """Fester Wert für die Auswahl; gibt die Meldung zurück."""
    nodes = ge.getSelected()
    if not nodes:
        return "Bitte mindestens ein Objekt auswählen."
    if children:
        nodes = [c for n in tools.top_level(nodes) for c in tools.subtree(n)]
    changed = 0
    for node in nodes:
        before = ge.getAttribute(node, "clipDistance")
        ge.setClipDistance(node, distance)
        changed += ge.getAttribute(node, "clipDistance") != before
    return f"Clipdistanz {distance:g} m: {changed} von {len(nodes)} Node(s) geändert"


def main():
    win = ge.Window(TITLE, width=900, height=620)
    row = win.group("Festen Wert setzen").row()
    dist = row.number("Clipdistanz (m)", 600, min=0, max=1000000, decimals=1,
                      tooltip="1000000 ist der Standard und entfernt das Attribut")
    children = row.checkbox("Auch für alle Kinder", True)
    row.button("Auf Auswahl setzen", lambda: report(set_fixed(dist.getValue(), children.getValue())))
    opts = win.group("Zu hohe Clipdistanzen suchen").row()
    factor = opts.number("Faktor", 55, min=1, max=10000, decimals=1,
                         tooltip="Erwartete Clipdistanz = Bounding-Sphere-Durchmesser × Faktor (auf 10 m aufgerundet)")
    only_sel = opts.checkbox("Nur Auswahl", False, tooltip="Nur die ausgewählten Objekte samt Kindern prüfen")
    log_ignored = opts.checkbox("Ignorierte protokollieren", False)
    info = win.label("„Prüfen“ ändert nichts, „Anpassen“ setzt die vorgeschlagenen Werte")
    text = win.textArea("", readOnly=True)  # füllt das Fenster
    last = []

    def report(message):
        info.setValue(message)
        print(message)

    def run(update):
        roots = ge.sortByHierarchy(ge.getSelected()) if only_sel.getValue() else ge.getRootNodes()
        if not roots:
            report("Nichts zu prüfen (keine Auswahl).")
            return
        found, lines = check(roots, factor.getValue(), log_ignored.getValue())
        last[:] = [n for n, _ in found]
        if update:
            for node, cd in found:
                ge.setClipDistance(node, cd)
        text.setValue("\n".join(lines))
        report(f"{len(found)} Clipdistanz(en) angepasst." if update else f"{len(found)} Shape(s) mit zu hoher Clipdistanz.")

    def select_found():
        nodes = [n for n in last if ge.isNode(n)]
        ge.setSelection(nodes)
        report(f"{len(nodes)} Shape(s) ausgewählt")

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Kopieren", lambda: ge.setClipboard(text.getValue()))
    bar.button("Gefundene auswählen", select_found)
    bar.button("Prüfen", lambda: run(False), tooltip="Trockenlauf, ändert nichts")
    bar.button("Anpassen", lambda: run(True), primary=True, tooltip="Clipdistanzen der gefundenen Shapes setzen")


main()
