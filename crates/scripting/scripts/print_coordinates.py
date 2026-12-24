# Name: Print Coordinates
# Description: Gibt Name, Position und Drehung aus oder <segment>-Einträge für Zäune
#
# Fasst die GE-Skripte „NamePosRot Anzeigen.lua“ und „Zaun.lua“ (Max) zusammen. Splines liefern für <segment> ihre Punkte.

from xml.sax.saxutils import quoteattr

import betterGE as ge
import betterGE_tools as tools


def main():
    win = ge.Window("Koordinaten ausgeben", width=760, height=600)
    g = win.group("Ausgabe")
    row = g.row()
    form = row.choice("Format", ["Name, Position, Drehung", "<segment> für Zäune"], 0, onChange=lambda _: show())
    target = row.choice("Objekte", ["Auswahl", "Kinder der Auswahl"], 0, onChange=lambda _: show())
    space = row.choice("Raum", ["Lokal", "Welt"], 0, onChange=lambda _: show())
    row = g.row()
    ident = row.textField("id", "SEGMENT", onChange=lambda _: show(), tooltip="Attribut id der <segment>-Einträge")
    ring = row.checkbox("Letzten Punkt mit dem ersten verbinden", False, onChange=lambda _: show())
    text = win.textArea("", readOnly=True)  # füllt das Fenster

    def position(n):
        return ge.getWorldTranslation(n) if space.getValue() else ge.getTranslation(n)

    def rotation(n):
        if not space.getValue():
            return ge.getRotation(n)
        return ge.getWorldRotation(n)

    def chains():
        """Listen zusammenhängender Punkte."""
        chosen, out = ge.getSelected(), []
        for s in [n for n in chosen if tools.is_spline(n)]:
            points = ge.getSplinePoints(s)
            if not space.getValue():
                points = [ge.worldToLocal(ge.getParent(s), *p) for p in points]
            out.append(points + points[:1] if ge.isSplineClosed(s) else points)
        nodes = [n for n in chosen if not tools.is_spline(n)]
        groups = [ge.getChildren(n) for n in nodes] if target.getValue() else [nodes]
        for g in groups:
            points = [position(n) for n in g]
            out.append(points + points[:1] if ring.getValue() and len(points) > 2 else points)
        return out

    def lines():
        if form.getValue():
            f = lambda p: " ".join(f"{v + 0.0:.6f}" for v in p)
            return [f'<segment start="{f(a)}" end="{f(b)}" id={quoteattr(ident.getValue())}/>' for c in chains() for a, b in zip(c, c[1:])]
        nodes = ge.getSelected()
        nodes = [c for n in nodes for c in ge.getChildren(n)] if target.getValue() else nodes
        fmt = lambda v, d, unit="": "(" + ", ".join(f"{round(x, d) + 0.0:.{d}f}{unit}" for x in v) + ")"
        return [f"Name: {ge.getName(n)} | Position: {fmt(position(n), 3)} | Rotation: {fmt(rotation(n), 1, '°')}" for n in nodes]

    def show():
        ident.setEnabled(form.getValue() == 1)
        ring.setEnabled(form.getValue() == 1)
        out = lines()
        text.setValue("\n".join(out))
        return len(out)

    def update():
        n = show()
        print(f"{n} Zeile(n) ausgegeben" if n else "Keine passenden Objekte ausgewählt")

    def copy():
        if text.getValue():
            ge.setClipboard(text.getValue())
            print(f"{len(text.getValue().splitlines())} Zeile(n) kopiert")

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Kopieren", copy)
    bar.button("Aus Auswahl", update, primary=True, tooltip="Aktuelle Auswahl ausgeben")
    show()


main()
