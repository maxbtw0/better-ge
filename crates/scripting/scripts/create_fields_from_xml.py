# Name: Create Fields from XML
# Description: Legt Felder aus einer XML-Datei mit Polygon-Koordinaten an (<Fields><Field><coordinate>)
#
# Verhalten wie das GE-Skript xmlToFields, passend zur Ausgabe von FS25_ImageToField:
#   <Fields><Field ID="1" X="-398" Y="957.5"><coordinate X="-52" Y="44.5"/>…</Field></Fields>
# X/Y sind Welt-X/Z in Metern, Koordinaten gelten relativ zum Feld. Stehen sie in mehreren <Loop>, ist die größte Fläche
# das Feld; die übrigen (Aussparungen) kennt das Spiel in einem Feldpolygon nicht und sie werden gemeldet.

import math
import os
import xml.etree.ElementTree as ET

import betterGE as ge
import betterGE_tools as tools


def area(points):
    return abs(sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(points, points[1:] + points[:1]))) / 2


def read(path, absolute):
    """([(Nummer, [(x, z), …])], Anzahl Aussparungen, Anzahl unbrauchbarer Einträge)"""
    fields, holes, broken = [], 0, 0
    for f in ET.parse(path).getroot().iter("Field"):
        try:
            x, z = (0.0, 0.0) if absolute else (float(f.get("X", 0)), float(f.get("Y", 0)))
            loops = []
            for box in f.findall("Loop") or [f]:
                points = [(x + float(c.get("X")), z + float(c.get("Y"))) for c in box.findall("coordinate")]
                points = [p for p, q in zip(points, points[-1:] + points) if math.dist(p, q) > 1e-3]
                loops.append(points)
            number = int(float(f.get("ID", len(fields) + 1)))
        except (TypeError, ValueError):
            broken += 1
            continue
        loops.sort(key=area, reverse=True)
        if not loops or len(loops[0]) < 3 or area(loops[0]) < 1:
            broken += 1
            continue
        holes += len(loops) - 1
        fields.append((number, loops[0]))
    return fields, holes, broken


def main():
    win = ge.Window("Felder aus XML anlegen", width=560, height=430)
    g = win.group("Datei")
    path = g.textField("XML-Datei", "", tooltip="Vollständiger Pfad")
    space = g.choice("Koordinaten", ["Relativ zum Feld (X/Y)", "Weltkoordinaten"], 0)
    g = win.group("Felder")
    simplify = g.checkbox("Punkte vereinfachen", True, onChange=lambda v: limit.setEnabled(v))
    limit = g.number("Schwelle (m²)", 1, min=0.01, max=1000, tooltip="Ecken fallen weg, wenn sie weniger Fläche ausmachen")
    paint = g.checkbox("Feldboden malen", False, tooltip="Gegrubberter Boden im Feldpolygon, wie „Felder neu malen“ im Field Toolkit")
    skip = g.checkbox("Vorhandene Feldnamen überspringen", True, tooltip="Sonst wird ein neues Feld mit freiem Namen angelegt")
    info = win.label("")

    def report(text):
        info.setValue(text)
        print(text)

    def run():
        file = path.getValue().strip().strip('"')
        if not os.path.isfile(file):
            return report(f"Datei nicht gefunden: {file or '–'}")
        if not tools.has_terrain():
            return report("Die Map hat kein Terrain")
        try:
            fields, holes, broken = read(file, space.getValue() == 1)
        except (ET.ParseError, OSError) as e:
            return report(f"Datei nicht lesbar: {e}")
        t = ge.getTerrainInfo()
        half, x0, z0 = t["size"] / 2, t["origin"][0], t["origin"][2]
        used = {ge.getName(n) for n in ge.getFields()}
        made, known, outside = [], 0, 0
        for number, points in fields:
            name = f"field{number:02d}"
            if name in used and skip.getValue():
                known += 1
                continue
            if any(abs(x - x0) > half or abs(z - z0) > half for x, z in points):
                outside += 1
                continue
            made.append(ge.createField(points, None if name in used else name, simplify=limit.getValue() if simplify.getValue() else 0))
            used.add(ge.getName(made[-1]))
        text = f"{len(made)} Feld(er) angelegt"
        if paint.getValue() and made:
            text += f", {ge.paintFieldGround(made)} Pixel Feldboden gemalt"
        for n, what in ((known, "gab es schon"), (outside, "außerhalb des Terrains"), (broken, "ohne brauchbares Polygon"),
                        (holes, "Aussparung(en) nicht übernommen")):
            if n:
                text += f", {n} {what}"
        if made:
            ge.setSelection(made)
        report(text)

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Felder anlegen", run, primary=True)


main()
