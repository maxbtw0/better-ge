# Name: Array Tool
# Description: Vervielfältigt die Auswahl wie Blenders Array-Modifier: Versatz, Rotation/Skalierung pro Schritt, Terrain
#
# Weiterentwicklung des GE-Skripts „Array.lua“ (Max), angelehnt an Blenders Array-Modifier:
# - Anzahl fest oder „Länge einpassen“ (so viele Kopien, wie in die Länge passen).
# - Konstanter Versatz in Metern und relativer Versatz in Objektgrößen (Bounding-Box), beide kombinierbar.
# - Raum „Lokal“ = Achsen des Objekts (wie das alte Skript), „Welt“ = Weltachsen.
# - Rotation und Skalierung pro Schritt: Schritt i ist die i-fach wiederholte Schrittmatrix
#   Versatz · Rotation · Skalierung (wie Blenders Objekt-Versatz). Mit Rotation entstehen Bögen und Kreise.
# - „Auf Terrain setzen“ setzt jede Kopie auf die Terrainhöhe (optional mit dem Abstand des Originals).
# - „In Gruppe zusammenfassen“ legt die Kopien in eine TransformGroup „<Name>_array“.
# Live-Vorschau: jede Änderung baut das Array sofort neu, auch während des Ziehens an einem Zahlenfeld (das ganze
# Ziehen ist ein Undo-Schritt). „Anwenden“ behält die Kopien und lässt das Fenster für das nächste Array offen;
# „Schließen“ oder das X entfernen eine nicht angewendete Vorschau. Jedes ausgewählte Objekt bekommt ein eigenes Array.

import math

import betterGE as ge

TITLE = "Array Tool"
MAX_COPIES = 10000


# ------------------------------------------------------------------ Matrizen (4 Zeilen à 4, Translation in Spalte 3)

def identity():
    return [[1.0 if r == c else 0.0 for c in range(4)] for r in range(4)]


def mul(a, b):
    return [[sum(a[r][k] * b[k][c] for k in range(4)) for c in range(4)] for r in range(4)]


def translation(x, y, z):
    m = identity()
    m[0][3], m[1][3], m[2][3] = x, y, z
    return m


def scaling(s):
    m = identity()
    m[0][0] = m[1][1] = m[2][2] = s
    return m


def rotation(rx, ry, rz):
    """Rz · Ry · Rx in Grad (Rotationsreihenfolge des GE)."""
    def rot(axis, deg):
        c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
        m = identity()
        i, j = [(1, 2), (2, 0), (0, 1)][axis]
        m[i][i], m[i][j], m[j][i], m[j][j] = c, -s, s, c
        return m
    return mul(rot(2, rz), mul(rot(1, ry), rot(0, rx)))


def rigid_frame(world, local_axes):
    """Bezugssystem am Pivot: Objektachsen (ohne Skalierung) oder Weltachsen."""
    f = identity()
    for r in range(3):
        f[r][3] = world[r][3]
    if local_axes:
        for c in range(3):
            length = math.sqrt(sum(world[r][c] ** 2 for r in range(3))) or 1.0
            for r in range(3):
                f[r][c] = world[r][c] / length
    return f


def rigid_inverse(f):
    inv = identity()
    for r in range(3):
        for c in range(3):
            inv[r][c] = f[c][r]
    for r in range(3):
        inv[r][3] = -sum(inv[r][k] * f[k][3] for k in range(3))
    return inv


def axis_scale(world):
    return [math.sqrt(sum(world[r][c] ** 2 for r in range(3))) for c in range(3)]


# ------------------------------------------------------------------ Array

def top_level(nodes):
    chosen = set(nodes)
    out = []
    for n in ge.sortByHierarchy(nodes):
        p = ge.getParent(n)
        while p is not None and p not in chosen:
            p = ge.getParent(p)
        if p is None:
            out.append(n)
    return out


class Settings:
    def __init__(self, w):
        self.fit_length = w["mode"].getValue() == 1
        self.count = int(w["count"].getValue())
        self.length = w["length"].getValue()
        self.local = w["space"].getValue() == 0
        self.const = [v.getValue() for v in w["const"]] if w["use_const"].getValue() else [0.0, 0.0, 0.0]
        self.rel = [v.getValue() for v in w["rel"]] if w["use_rel"].getValue() else [0.0, 0.0, 0.0]
        self.rot = [v.getValue() for v in w["rot"]]
        self.scale = w["scale"].getValue()
        self.terrain = w["terrain"].getValue()
        self.keep_height = w["keep_height"].getValue()
        self.group = w["group"].getValue()


def offset_of(node, s, world):
    """Versatz pro Schritt im Bezugssystem (Meter)."""
    off = list(s.const)
    if any(s.rel):
        box = ge.getBoundingBox(node)
        if box is None:
            print(f"„{ge.getName(node)}“ hat keine Geometrie: relativer Versatz ist 0")
        else:
            scale = axis_scale(world)
            for i in range(3):
                off[i] += s.rel[i] * (box[1][i] - box[0][i]) * scale[i]
    return off


def plan(node, s):
    """Weltmatrizen der Kopien eines Nodes (ohne Original)."""
    world = ge.getWorldMatrix(node)
    off = offset_of(node, s, world)
    if s.fit_length:
        step_len = math.sqrt(sum(v * v for v in off))
        if step_len < 1e-6:
            return []
        count = int(math.floor(s.length / step_len + 1e-6)) + 1
    else:
        count = s.count
    count = min(count, MAX_COPIES + 1)

    frame = rigid_frame(world, s.local)
    to_frame = mul(rigid_inverse(frame), world)
    step = mul(translation(*off), mul(rotation(*s.rot), scaling(s.scale)))

    height_offset = 0.0
    if s.terrain and s.keep_height:
        h = ge.getTerrainHeight(world[0][3], world[2][3])
        height_offset = world[1][3] - h if h is not None else 0.0

    out = []
    acc = identity()
    for _ in range(1, count):
        acc = mul(acc, step)
        m = mul(frame, mul(acc, to_frame))
        if s.terrain:
            h = ge.getTerrainHeight(m[0][3], m[2][3])
            if h is not None:
                m[1][3] = h + height_offset
        out.append(m)
    return out


def build(node, matrices, group, created):
    """Legt die Kopien an; neue Top-Level-Nodes landen in `created`. Gibt die Kopien zurück."""
    parent = ge.getParent(node)
    container = None
    if group and matrices:
        container = ge.createTransformGroup(ge.getName(node) + "_array", parent)
        created.append(container)
    copies = []
    last = node  # jede Kopie hinter die vorige: Reihenfolge in der Hierarchie = Schrittreihenfolge
    for m in matrices:
        copy = ge.duplicate(last)
        last = copy
        if container is not None:
            ge.setParent(copy, container)
        else:
            created.append(copy)
        ge.setWorldMatrix(copy, m)
        copies.append(copy)
    return copies


def main():
    # Schließen über das X entfernt die Vorschau (cancel ist weiter unten definiert).
    win = ge.Window(TITLE, width=470, height=720, onClose=lambda: cancel())
    # created: alle je für die laufende Vorschau angelegten Nodes (Ids werden nie wiederverwendet; ein Undo kann
    # ältere Vorschauen zurückholen, die beim nächsten Neuaufbau ebenfalls verschwinden müssen).
    # copies/signature: aktuelle Vorschau, damit reine Lageänderungen (Ziehen) nur verschieben statt neu anlegen.
    state = {"sources": [], "created": [], "copies": [], "signature": None}
    w = {}

    def clear():
        for n in reversed(state["created"]):
            if ge.isNode(n):
                ge.delete(n)
        state["copies"], state["signature"] = [], None

    def regenerate():
        sources = [n for n in state["sources"] if ge.isNode(n)]
        if not sources:
            clear()
            w["info"].setValue("Keine Quelle: Objekte auswählen und „Auswahl übernehmen“ klicken")
            return
        s = Settings(w)
        if s.terrain and not ge.hasTerrain():
            print("Kein Terrain geladen: „Auf Terrain setzen“ wird ignoriert")
            s.terrain = False
        plans = [plan(n, s) for n in sources]
        signature = (tuple(sources), tuple(len(p) for p in plans), s.group)
        current = state["copies"]
        if signature == state["signature"] and all(ge.isNode(c) for cs in current for c in cs):
            for cs, matrices in zip(current, plans):
                for c, m in zip(cs, matrices):
                    ge.setWorldMatrix(c, m)
        else:
            clear()
            state["copies"] = [build(n, p, s.group, state["created"]) for n, p in zip(sources, plans)]
            state["signature"] = signature
        ge.setSelection(sources)
        total = sum(len(p) for p in plans)
        w["info"].setValue(f"Vorschau: {total} Kopie(n)")

    def changed(_=None):
        fit = w["mode"].getValue() == 1
        w["length"].setEnabled(fit)
        w["count"].setEnabled(not fit)
        w["keep_height"].setEnabled(w["terrain"].getValue())
        for v in w["const"]:
            v.setEnabled(w["use_const"].getValue())
        for v in w["rel"]:
            v.setEnabled(w["use_rel"].getValue())
        w["refresh"].setEnabled(not w["live"].getValue())
        if w["live"].getValue():
            regenerate()

    def show_sources():
        sources = state["sources"]
        names = ", ".join(ge.getName(n) for n in sources[:3])
        if len(sources) > 3:
            names += f" (+{len(sources) - 3})"
        w["source"].setValue("Quelle: " + (names or "–"))

    def take_selection():
        clear()
        state["sources"] = top_level(ge.getSelected())
        show_sources()
        if state["sources"]:
            changed()
        else:
            w["info"].setValue("Keine Objekte ausgewählt")

    def apply():
        if not w["live"].getValue() or state["signature"] is None:
            regenerate()
        n = sum(len(cs) for cs in state["copies"] if cs)
        # Die Kopien gehören jetzt zur Szene; das Fenster bleibt für das nächste Array offen.
        state.update(sources=[], created=[], copies=[], signature=None)
        show_sources()
        print(f"Array angewendet: {n} Kopie(n)")
        w["info"].setValue(f"{n} Kopie(n) angewendet. Für ein neues Array Objekte auswählen und „Auswahl übernehmen“.")

    def cancel():
        clear()

    def cancel_and_close():
        clear()
        state["created"] = []
        win.close()

    row = win.row()
    w["source"] = row.label("Quelle: –")
    row.button("Auswahl übernehmen", take_selection, width=150, tooltip="Ausgewählte Objekte als Quelle verwenden")

    g = win.group("Anzahl")
    w["mode"] = g.choice("Modus", ["Feste Anzahl", "Länge einpassen"], 0, onChange=changed)
    w["count"] = g.number("Anzahl (mit Original)", 5, min=1, max=MAX_COPIES + 1, decimals=0, onChange=changed)
    w["length"] = g.number("Länge (m)", 20, min=0, max=100000, decimals=2, onChange=changed)

    g = win.group("Versatz pro Schritt")
    w["space"] = g.choice("Raum", ["Lokal (Objektachsen)", "Welt"], 0, onChange=changed)
    w["use_const"] = g.checkbox("Konstanter Versatz (m)", False, onChange=changed)
    row = g.row()
    w["const"] = [row.number(a, 0, decimals=3, onChange=changed) for a in "XYZ"]
    w["use_rel"] = g.checkbox("Relativer Versatz (× Objektgröße)", True, onChange=changed)
    row = g.row()
    w["rel"] = [row.number(a, v, decimals=3, onChange=changed) for a, v in zip("XYZ", (1, 0, 0))]

    g = win.group("Rotation und Skalierung pro Schritt")
    row = g.row()
    w["rot"] = [row.number(a + " °", 0, min=-360, max=360, decimals=2, onChange=changed) for a in "XYZ"]
    w["scale"] = g.number("Skalierung", 1, min=0.01, max=100, decimals=3, onChange=changed)

    g = win.group("Platzierung")
    w["terrain"] = g.checkbox("Auf Terrain setzen", False, onChange=changed)
    w["keep_height"] = g.checkbox("Abstand des Originals zum Terrain beibehalten", False, onChange=changed)
    w["group"] = g.checkbox("In Gruppe zusammenfassen", False, onChange=changed)

    w["info"] = win.label("")

    bar = win.footer()
    w["live"] = bar.checkbox("Live-Vorschau", True, onChange=changed,
                             tooltip="Jede Änderung, auch beim Ziehen, baut das Array sofort neu")
    bar.button("Schließen", cancel_and_close, tooltip="Vorschau entfernen und Fenster schließen")
    w["refresh"] = bar.button("Aktualisieren", regenerate, tooltip="Vorschau neu erzeugen (ohne Live-Vorschau)")
    bar.button("Anwenden", apply, primary=True, tooltip="Kopien behalten; das Fenster bleibt für das nächste Array offen")
    w["refresh"].setEnabled(False)

    take_selection()


main()
