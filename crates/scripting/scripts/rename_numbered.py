# Name: Rename Numbered
# Description: Benennt die Auswahl oder ihre Kinder fortlaufend um, z. B. lightNode001, lightNode002, …
#
# Erweiterung des GE-Skripts „Name.lua“ (Max) um ein Fenster mit Vorsatz, Startnummer, Stellen und Vorschau.

import betterGE as ge


def main():
    win = ge.Window("Nummeriert umbenennen", width=430, height=440)
    g = win.group("Objekte")
    target = g.choice("Ziel", ["Auswahl", "Direkte Kinder der Auswahl"], 1 if len(ge.getSelected()) == 1 else 0,
                      onChange=lambda _: show())
    order = g.choice("Reihenfolge", ["Wie im Szenenbaum", "Wie ausgewählt"], 0, onChange=lambda _: show())
    g = win.group("Name")
    prefix = g.textField("Vorsatz", "lightNode", onChange=lambda _: show())
    suffix = g.textField("Nachsatz", "", onChange=lambda _: show())
    start = g.number("Erste Nummer", 1, min=0, max=1000000, decimals=0, onChange=lambda _: show())
    digits = g.number("Stellen", 3, min=1, max=9, decimals=0, onChange=lambda _: show(), tooltip="Mit Nullen aufgefüllt, z. B. 3 für 001")
    restart = g.checkbox("Nummern je Elternteil neu beginnen", False)
    info = win.label("")

    def nodes():
        """Gruppen von Nodes, die zusammen nummeriert werden."""
        chosen = ge.getSelected()
        chosen = ge.sortByHierarchy(chosen) if order.getValue() == 0 else chosen
        return [ge.getChildren(n) for n in chosen] if target.getValue() == 1 else [chosen]

    def name(i):
        return f"{prefix.getValue()}{int(start.getValue()) + i:0{int(digits.getValue())}d}{suffix.getValue()}"

    def show():
        order.setEnabled(target.getValue() == 0 or len(ge.getSelected()) > 1)
        restart.setEnabled(target.getValue() == 1)
        n = sum(len(g) for g in nodes())
        info.setValue(f"{n} Objekt(e), z. B. {name(0)}" if n else "Nichts zum Umbenennen ausgewählt")

    def run():
        i = total = 0
        for group in nodes():
            if restart.getValue() and target.getValue() == 1:
                i = 0
            for n in group:
                if ge.getName(n) != name(i):
                    ge.setName(n, name(i))
                    total += 1
                i += 1
        show()
        print(f"{total} Objekt(e) umbenannt" if total or i else "Nichts zum Umbenennen ausgewählt")

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Umbenennen", run, primary=True)
    show()


main()
