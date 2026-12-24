# Name: Scatter Foliage by Info Layer
# Description: Setzt je Wert eines Info-Layers Bodentextur, Grundbewuchs und eine zufällige Pflanzenmischung
#
# Verhalten angelehnt an FoliageCreator (KR-Softwares), aber mit Fenster statt Tabelle im Quelltext: Zu jedem Wert des
# Info-Layers gehört eine Regel. Regeln bleiben bis zum Beenden des Editors erhalten.

import betterGE as ge
import betterGE_tools as tools

TITLE = "Vegetation nach Info-Layer"
SLOTS = 5


def main():
    textures, types = tools.ground_textures(), tools.foliage_types()
    rules = tools.session.setdefault("scatter rules", {})  # (Layer, Gruppe, Wert) → Einstellungen
    win = ge.Window(TITLE, width=500, height=790)
    state = {"key": None}

    g = win.group("Info-Layer")
    picker = tools.LayerPicker(g, lambda: switch())
    g = win.group("Regel für diesen Wert")
    texture = g.choice("Bodentextur", ["Nicht ändern"] + textures, onChange=lambda _: store())
    base = g.choice("Grundbewuchs", ["Nicht ändern"] + types, onChange=lambda _: store(), tooltip="Wächst auf der ganzen Fläche")
    base_state = g.number("Zustand", 1, min=1, max=1023, decimals=0, onChange=lambda _: store(), tooltip="Wachstumsstufe wie im Terrain-Pinsel")
    g = win.group("Zufallsmischung für diesen Wert")
    density = g.number("Dichte (%)", 30, min=0, max=100, decimals=0, onChange=lambda _: store(), tooltip="Anteil der Fläche mit Pflanzen aus der Mischung")
    mix = []
    for _ in range(SLOTS):
        row = g.row()
        mix.append((row.choice("", ["–"] + types, onChange=lambda _: store()),
                    row.number("Zustand", 1, min=1, max=1023, decimals=0, onChange=lambda _: store()),
                    row.number("Gewicht", 1, min=0, max=100, decimals=1, onChange=lambda _: store(), tooltip="Doppeltes Gewicht = doppelt so häufig")))
    g = win.group("Für alle Regeln")
    patch = g.number("Fleckgröße (m)", 1, min=0, max=100, tooltip="Größe der Flecken der Mischung, 0 = einzelne Pixel")
    keep_fields = g.checkbox("Felder aussparen", True, tooltip="Nicht auf Feldboden")
    seed = tools.seed_row(g)
    info = win.label("")

    fields = [texture, base, base_state, density] + [w for row in mix for w in row]
    empty = [0, 0, 1, 30] + [0, 1, 1] * SLOTS

    def enable():
        base_state.setEnabled(base.getValue() > 0)
        used = False
        for kind, st, weight in mix:
            st.setEnabled(kind.getValue() > 0)
            weight.setEnabled(kind.getValue() > 0)
            used = used or kind.getValue() > 0
        density.setEnabled(used)

    def active(rule):
        return rule[0] > 0 or rule[1] > 0 or rule[3] > 0 and any(rule[4 + 3 * i] > 0 and rule[6 + 3 * i] > 0 for i in range(SLOTS))

    def names(rule):
        """Regel mit Namen statt Listenplätzen, damit sie auch nach dem Wechsel der Map stimmt."""
        name = lambda i, options: options[i - 1] if i else None
        return [name(rule[0], textures), name(rule[1], types)] + rule[2:4] + [
            name(v, types) if k % 3 == 0 else v for k, v in enumerate(rule[4:])]

    def places(rule):
        place = lambda n, options: options.index(n) + 1 if n in options else 0
        return [place(rule[0], textures), place(rule[1], types)] + rule[2:4] + [
            place(v, types) if k % 3 == 0 else v for k, v in enumerate(rule[4:])]

    def current():
        """Regeln des gewählten Info-Layers und seiner Gruppe."""
        layer = state["key"][:2] if state["key"] else None
        return {k[2]: places(r) for k, r in rules.items() if k[:2] == layer}

    def count():
        values = sorted(current())
        info.setValue(f"Regeln für Wert {', '.join(str(v) for v in values)}" if values else "Noch keine Regel")

    def switch():
        if not picker.planes:
            info.setValue("Die Map hat keine Info-Layer")
            return
        group = picker.group()
        state["key"] = (picker.plane()["name"], group and group["name"], picker.value())
        for w, v in zip(fields, places(rules[state["key"]]) if state["key"] in rules else empty):
            w.setValue(v)
        enable()
        count()

    def store():
        enable()
        if state["key"] is None:
            return
        rule = [w.getValue() for w in fields]
        if active(rule):
            rules[state["key"]] = names(rule)
        else:
            rules.pop(state["key"], None)
        count()

    def grow(value, rule):
        """Wendet eine Regel an; geänderte (Textur-Texel, Foliage-Pixel)."""
        plane, group = picker.key()
        where = [(plane, group, value)] + (tools.not_on_fields() if keep_fields.getValue() else [])
        ground = ge.paintGroundTextureArea(textures[rule[0] - 1], onPlane=where) if rule[0] else 0
        plants = ge.paintFoliageArea(types[rule[1] - 1], int(rule[2]), onPlane=where) if rule[1] else 0
        parts = [(types[rule[4 + 3 * i] - 1], int(rule[5 + 3 * i]), rule[6 + 3 * i]) for i in range(SLOTS) if rule[4 + 3 * i]]
        total, low = sum(p[2] for p in parts), 0.0
        for name, st, weight in parts:
            if weight > 0:
                high = low + weight / total * rule[3] / 100
                plants += ge.paintFoliageArea(name, st, onPlane=where, share=(low, high), patch=patch.getValue(),
                                              seed=int(seed.getValue()) + value * 7919)
                low = high
        return ground, plants

    def run(only=None):
        chosen = {v: r for v, r in sorted(current().items()) if v and (only is None or v == only)}
        if not chosen:
            info.setValue("Keine Regel für einen Wert ab 1")
            return
        if any(r[0] for r in chosen.values()) and any(g[2] is None for g in ge.getGroundTextures()):
            info.setValue("Die Bodentexturen werden noch geladen, bitte gleich noch einmal")
            return
        done = [grow(v, r) for v, r in chosen.items()]
        text = f"{len(chosen)} Regel(n) angewendet: {sum(d[0] for d in done)} Texel Bodentextur, {sum(d[1] for d in done)} Pixel Foliage geändert"
        print(text)
        info.setValue(text)

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Nur dieser Wert", lambda: run(picker.value()))
    bar.button("Alle Regeln", run, primary=True, tooltip="Alle Regeln des gewählten Info-Layers in einem Schritt")
    switch()


main()
