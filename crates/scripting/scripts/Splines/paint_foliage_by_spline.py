# Name: Paint Foliage and Info Layer by Spline
# Description: Malt oder löscht Foliage und Info-Layer entlang der ausgewählten Splines
#
# Fasst PaintFoliageBySpline und die Mal-Funktionen des Map Toolkit (Utils) zusammen.

import betterGE as ge
import betterGE_tools as tools

ACTIONS = ["Foliage malen", "Foliage-Typ löschen", "Alle Foliage löschen", "Info-Layer malen", "Info-Layer löschen"]


def main():
    types = tools.foliage_types()
    win = ge.Window("Foliage und Info-Layer an Spline", width=460, height=730)
    g = win.group("Aktion")
    action = g.choice("Aktion", ACTIONS, 0, onChange=lambda _: enable(),
                      tooltip="Info-Layer löschen setzt die gewählten Kanäle auf 0")
    kind = g.choice("Foliage", types or ["–"])
    state = g.number("Zustand", 1, min=1, max=1023, decimals=0, tooltip="Wachstumsstufe wie im Terrain-Pinsel")
    picker = tools.LayerPicker(g)

    g = win.group("Streifen")
    width = g.number("Breite (m)", 4, min=0.1, max=1000, tooltip="Gesamte Breite")
    gap = g.number("Mitte aussparen (m)", 0, min=0, max=999, tooltip="Breite, die in der Mitte frei bleibt, z. B. für eine Straße")
    side = g.choice("Seite", ["Beide", "Links", "Rechts"], 0, tooltip="In Laufrichtung der Spline")
    keep_fields = g.checkbox("Felder aussparen", True, tooltip="Nicht auf Feldboden malen oder löschen")

    g = win.group("Zufall")
    share = g.number("Dichte (%)", 100, min=0, max=100, decimals=0)
    patch = g.number("Fleckgröße (m)", 1, min=0, max=100, tooltip="Größe der bewachsenen Flecken, 0 = einzelne Pixel")
    fray = g.number("Ausfransen (± m)", 0, min=0, max=50, tooltip="Lässt die Ränder des Streifens unregelmäßig verlaufen")
    seed = tools.seed_row(g)
    info = win.label("Wirkt auf die ausgewählten Splines")

    def enable():
        a = action.getValue()
        kind.setEnabled(a < 2 and bool(types))
        state.setEnabled(a == 0 and bool(types))
        picker.setEnabled(a >= 3)
        if a == 4:
            picker.named.setEnabled(False)
            picker.value_box.setEnabled(False)

    def paint(splines):
        half, inner = width.getValue() / 2, gap.getValue() / 2
        if inner >= half:
            return "Die Aussparung ist so breit wie der Streifen"
        a = action.getValue()
        if a < 2 and not types or a >= 3 and not picker.planes:
            return "Die Map hat keine solche Ebene"
        options = dict(splines=splines, inner=inner, outer=half, side=["both", "left", "right"][side.getValue()], fray=fray.getValue(),
                       share=(0.0, share.getValue() / 100), patch=patch.getValue(), seed=int(seed.getValue()))
        if keep_fields.getValue():
            options["onPlane"] = tools.not_on_fields()
        if a < 2:
            name = types[kind.getValue()]
            n = ge.paintFoliageArea(name, int(state.getValue()) if a == 0 else 1, remove=a == 1, **options)
        elif a == 2:
            n = sum(ge.paintDataPlaneArea(p["id"], 0, **options) for p in ge.getDataPlanes() if p["kind"] == "foliage")
        else:
            plane, group = picker.key()
            n = ge.paintDataPlaneArea(plane, picker.value() if a == 3 else 0, group, **options)
        return f"{ACTIONS[a]} an {len(splines)} Spline(s): {n} Pixel geändert"

    def run():
        splines = tools.usable_splines()
        text = paint(splines) if splines else "Keine passende Spline ausgewählt"
        if splines:
            print(text)
        info.setValue(text)

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Ausführen", run, primary=True)
    enable()


main()
