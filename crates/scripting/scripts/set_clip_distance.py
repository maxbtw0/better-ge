# Name: Set Clip Distance
# Description: Setzt die Clipdistanz der ausgewählten Objekte (optional auch aller Kinder) auf einen Wert
#
# Nachbau des GE-Skripts „Clip.lua“ (Max) mit Fenster: Wert eingeben, Kinder per Checkbox einbeziehen.
# 1000000 ist der GE-Standard und entfernt das Attribut wieder (wie im Attributfenster).

import betterGE as ge

TITLE = "Set Clip Distance"


def targets(selection, children):
    seen = set()
    stack = list(reversed(selection))
    while stack:
        node = stack.pop()
        if node in seen:
            continue
        seen.add(node)
        yield node
        if children:
            stack.extend(reversed(ge.getChildren(node)))


def main():
    win = ge.Window(TITLE, width=320)
    dist = win.number("Clipdistanz (m)", 600, min=0, max=1000000, decimals=1)
    children = win.checkbox("Auch für alle Kinder", True)
    win.label("1000000 = Standard (Attribut wird entfernt)")
    bar = win.footer()

    def apply():
        selection = ge.getSelected()
        if not selection:
            print("Bitte mindestens ein Objekt auswählen.")
            return
        d = dist.getValue()
        changed = total = 0
        for node in targets(selection, children.getValue()):
            total += 1
            before = ge.getAttribute(node, "clipDistance")
            ge.setClipDistance(node, d)
            if ge.getAttribute(node, "clipDistance") != before:
                changed += 1
        print(f"Clipdistanz {d:g} m: {changed} von {total} Node(s) geändert")

    bar.button("Setzen", apply, primary=True)


main()
