# Name: Export Spline
# Description: Speichert ausgewählte Splines als CSV, OBJ oder XML-Koordinaten
#
# Ersetzt Spline CSV Creator (mit und ohne OBJ), METools „Spline Exporter“ und GES_SplineToCoord. Formate:
# - CSV: eine Zeile je Punkt, für das Blender-Add-on „SplineCSV“ in der Reihenfolge Z, X, Y
# - OBJ: Punkte und Kanten in Weltkoordinaten (Y zeigt nach oben)
# - XML: <SplineCoords> mit Länge, Mitte, Punkten und Richtungen wie GES_SplineToCoord

import math
import os
import re
from xml.sax.saxutils import quoteattr

import betterGE as ge
import betterGE_tools as tools

FORMATS = [("CSV", ".csv"), ("OBJ", ".obj"), ("XML-Koordinaten", ".xml")]
ORDERS = [("X, Y, Z", (0, 1, 2)), ("Z, X, Y (Blender SplineCSV)", (2, 0, 1)), ("X, Z", (0, 2))]


def num(v):
    text = f"{v:.6f}".rstrip("0").rstrip(".")
    return "0" if text == "-0" else text


def file_name(name):
    return re.sub(r'[<>:"/\\|?*\x00-\x1f]', "_", name).strip(" .") or "spline"


def default_folder():
    path = ge.getMapPath()
    return os.path.join(os.path.dirname(path), "splines").replace("\\", "/") if path else ""


def main():
    win = ge.Window("Spline exportieren", width=600, height=730)
    g = win.group("Format")
    form = g.choice("Format", [f[0] for f in FORMATS], 0, onChange=lambda _: enable())
    order = g.choice("Spalten", [o[0] for o in ORDERS], 0)
    header = g.checkbox("Kopfzeile mit Spaltennamen", False)
    g = win.group("Punkte")
    mode = g.choice("Punkte", ["Gleichmäßiger Abstand", "Punkte der Spline"], 0, onChange=lambda _: enable())
    spacing = g.number("Abstand (m)", 1, min=0.05, max=10000, tooltip="Der letzte Punkt liegt immer auf dem Ende der Spline")
    height = g.choice("Höhe", ["Spline", "Terrain"], 0)
    g = win.group("Ziel")
    folder = g.textField("Ordner", default_folder(), tooltip="Eine Datei je Spline, benannt nach der Spline")
    overwrite = g.checkbox("Vorhandene Dateien überschreiben", False)
    g = win.group("Inhalt")
    text = g.textArea("", readOnly=True, height=160)
    info = win.label("Wirkt auf die ausgewählten Splines")

    def enable():
        order.setEnabled(form.getValue() == 0)
        header.setEnabled(form.getValue() == 0)
        spacing.setEnabled(mode.getValue() == 0)

    def points(spline):
        """[(Position, Richtung)], geschlossene Splines ohne Wiederholung des Anfangs."""
        total, closed = ge.getSplineLength(spline), ge.isSplineClosed(spline)
        if mode.getValue() == 1:
            at = ge.getSplinePointDistances(spline)
        else:
            step = spacing.getValue()
            if total / step > 1e6:
                raise ValueError("Mehr als eine Million Punkte: Abstand vergrößern")
            at = [i * step for i in range(math.ceil(total / step - 1e-4))] + ([] if closed else [total])
        out = ge.sampleSplineAt(spline, at)
        if height.getValue() == 1:
            ground = [tools.ground(p[0], p[2]) for p, _ in out]
            out = [((p[0], p[1] if h is None else h, p[2]), d) for (p, d), h in zip(out, ground)]
        return out

    def csv(spline, pts):
        axes = ORDERS[order.getValue()][1]
        lines = [", ".join("XYZ"[a] for a in axes)] if header.getValue() else []
        return lines + [", ".join(num(p[a]) for a in axes) for p, _ in pts]

    def obj(spline, pts):
        n = len(pts)
        lines = ["# Better GE", f"o {file_name(ge.getName(spline)).replace(' ', '_')}"]
        lines += ["v " + " ".join(num(v) for v in p) for p, _ in pts]
        lines += [f"l {i} {i + 1}" for i in range(1, n)]
        return lines + ([f"l {n} 1"] if ge.isSplineClosed(spline) and n > 2 else [])

    def xml(spline, pts):
        total = ge.getSplineLength(spline)
        center = ge.getSplinePosition(spline, total / 2)
        step = spacing.getValue() if mode.getValue() == 0 else 0
        attrs = lambda names, values: " ".join(f'{k}="{num(v)}"' for k, v in zip(names, values))
        lines = ['<?xml version="1.0" encoding="utf-8" standalone="no" ?>', "<SplineCoords>",
                 f"    <param name={quoteattr(ge.getName(spline))} len=\"{num(total)}\" segment=\"{num(step)}\" points=\"{len(pts)}\"/>",
                 f'    <center {attrs("xyz", center)}/>', "    <Points>"]
        lines += [f'        <v {attrs(("x", "y", "z", "dx", "dy", "dz"), p + d)}/>' for p, d in pts]
        return lines + ["    </Points>", "</SplineCoords>"]

    def collect():
        """[(Name, Punktzahl, Text)] je ausgewählter Spline."""
        splines = tools.selected_splines()
        if not splines:
            print("Keine Spline ausgewählt.")
            info.setValue("Keine Spline ausgewählt")
        write = (csv, obj, xml)[form.getValue()]
        out = []
        try:
            for s in splines:
                pts = points(s)
                out.append((ge.getName(s), len(pts), "\n".join(write(s, pts)) + "\n"))
        except ValueError as e:
            print(e)
            info.setValue(str(e))
            return []
        return out

    def copy():
        parts = collect()
        if parts:
            text.setValue("\n".join(p[2] for p in parts))
            ge.setClipboard(text.getValue())
            info.setValue(f"{len(parts)} Spline(s) mit {sum(p[1] for p in parts)} Punkt(en) kopiert")

    def save():
        parts = collect()
        if not parts:
            return
        target = folder.getValue().strip()
        if not os.path.isabs(target):
            info.setValue("Bitte einen vollständigen Ordnerpfad angeben")
            return
        ending, used, files = FORMATS[form.getValue()][1], set(), []
        for name, _, content in parts:
            base = stem = file_name(name)
            i = 2
            while stem.lower() in used:
                stem, i = f"{base}_{i}", i + 1
            used.add(stem.lower())
            files.append((os.path.join(target, stem + ending), content))
        existing = [os.path.basename(f) for f, _ in files if os.path.exists(f)]
        if existing and not overwrite.getValue():
            info.setValue(f"{len(existing)} Datei(en) gibt es schon, z. B. {existing[0]}. Nichts gespeichert")
            print(info.getValue())
            return
        try:
            os.makedirs(target, exist_ok=True)
            for path, content in files:
                with open(path, "w", encoding="utf-8", newline="\n") as f:
                    f.write(content)
        except OSError as e:
            info.setValue(f"Speichern fehlgeschlagen: {e}")
            print(info.getValue())
            return
        text.setValue("\n".join(p[2] for p in parts))
        message = f"{len(files)} Spline(s) mit {sum(p[1] for p in parts)} Punkt(en) gespeichert in {target}"
        info.setValue(message)
        print(message)

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Kopieren", copy, tooltip="Inhalt in die Zwischenablage statt in eine Datei")
    bar.button("Speichern", save, primary=True)
    enable()


main()
