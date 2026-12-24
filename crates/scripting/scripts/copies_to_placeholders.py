# Name: Copies to Placeholders
# Description: Setzt eine Kopie eines Objekts an jedes Kind einer Gruppe, mit Live-Vorschau
#
# Erweiterung des GE-Skripts „Lightmaster.lua“ (Max). Dort galten die lokalen Werte des Platzhalters im Elternteil des
# Objekts; hier zählt die Lage im Weltraum, damit die Kopien auch bei verschobenen Gruppen richtig sitzen.
# Beim Öffnen gilt wie im Original: zuerst die Platzhalter-Gruppe auswählen, dann das Objekt dazu.

import betterGE as ge
import betterGE_tools as tools


def placeholders():
    """Kinder einer ausgewählten Gruppe oder mehrere ausgewählte Nodes selbst."""
    nodes = ge.getSelected()
    if len(nodes) == 1:
        return ge.getChildren(nodes[0])
    return ge.sortByHierarchy(nodes)


class Copies(tools.LiveTool):
    TITLE = "Kopien an Platzhalter"
    WIDTH, HEIGHT = 460, 440

    def build(self, win):
        live = self.changed
        g = win.group("Quellen")
        self.source(g, "places", "Platzhalter", placeholders, "Die Kinder der ausgewählten Gruppe oder mehrere ausgewählte Nodes")
        self.source(g, "objects", "Objekt", lambda: ge.getSelected()[:1], "Wird an jeden Platzhalter kopiert")
        g = win.group("Kopien")
        self.turn = g.checkbox("Drehung des Platzhalters übernehmen", True, onChange=live)
        self.size = g.checkbox("Größe des Platzhalters übernehmen", False, onChange=live, tooltip="Zusätzlich zur Größe des Objekts")
        self.place = g.choice("Ablegen", ["Neben dem Objekt", "In neuer Gruppe", "Unter dem Platzhalter"], 0, onChange=live)
        self.number = g.checkbox("Namen durchnummerieren", True, onChange=live, tooltip="Name_001, Name_002, …")

    def first_sources(self):
        nodes = ge.getSelected()
        if len(nodes) == 2:
            return {"places": ge.getChildren(nodes[0]), "objects": nodes[1:]}
        return {"places": placeholders() if len(nodes) == 1 else [], "objects": []}

    def update(self):
        objects = self.sources["objects"]
        places = [p for p in self.sources["places"] if p not in objects]
        if not objects or not places:
            self.preview.clear()
            return "Platzhalter und Objekt auswählen und jeweils „Aus Auswahl“ klicken"
        source = objects[0]
        world = ge.getWorldMatrix(source)
        matrices = [self.matrix(world, ge.getWorldMatrix(p)) for p in places]
        name = ge.getName(source)
        signature = (source, tuple(places), self.place.getValue(), self.number.getValue())
        if self.preview.reuse(signature):
            ge.setWorldMatrices(self.preview.nodes, matrices)
        else:
            where = self.place.getValue()
            if where == 2:
                made = ge.duplicateManyTo([(source, [m], p) for m, p in zip(matrices, places)])
            else:
                made = [ge.duplicateManyTo([(source, matrices, name + "_copies" if where == 1 else None)])[0]]
            self.preview.nodes = [c for copies, _ in made for c in copies]
            group = made[0][1]
            self.preview.created.extend([group] if group is not None else self.preview.nodes)
            if self.number.getValue():
                for i, n in enumerate(self.preview.nodes):
                    ge.setName(n, f"{name}_{i + 1:03d}")
        return f"Vorschau: {len(places)} Kopie(n) von „{name}“"

    def matrix(self, world, place):
        if self.turn.getValue():
            axes = [tools.normalize(tools.axis(place, i)) for i in range(3)]
            axes = tools.scaled(axes, tools.axis_scale(world))
        else:
            axes = [tools.axis(world, i) for i in range(3)]
        if self.size.getValue():
            axes = tools.scaled(axes, tools.axis_scale(place))
        return tools.matrix(tools.position_of(place), *axes)

    def applied(self, n):
        return f"{n} Kopie(n) angelegt."


Copies()
