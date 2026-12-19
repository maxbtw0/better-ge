# Name: Make Visible (incl. Children)
# Description: Macht alle ausgewählten Objekte und ihre gesamte Hierarchie (alle Kinder) sichtbar
#
# Nachbau des GE-Skripts „Visibility.lua“ (Max). Ein Lauf ist ein Undo-Schritt.

import betterGE as ge


def main():
    selection = ge.getSelected()
    if not selection:
        print("Keine Objekte ausgewählt.")
        return
    changed = total = 0
    seen = set()
    stack = list(selection)
    while stack:
        node = stack.pop()
        if node in seen:  # Kind und Elternteil können beide ausgewählt sein
            continue
        seen.add(node)
        total += 1
        if not ge.getVisibility(node):
            ge.setVisibility(node, True)
            changed += 1
        stack.extend(ge.getChildren(node))
    print(f"{changed} von {total} Node(s) sichtbar gemacht (Auswahl samt Hierarchie)")


main()
