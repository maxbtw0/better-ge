# Name: Random Rotation
# Description: Dreht die ausgewählten Objekte zufällig um die gewählten Achsen (Bereich und Raster einstellbar)
#
# Nachbau des GE-Skripts „Random Rotation.lua“ (Max) mit kleinem Fenster statt fest eingestellter Achsen.
# Wie im Original wird der Winkel der gewählten Achsen ersetzt (lokale Rotation), die anderen bleiben.
# „Raster“ > 0 wählt nur Vielfache davon (z. B. 90 → 0/90/180/270), 0 = stufenlos.

import random

import betterGE as ge

TITLE = "Random Rotation"


def random_angle(lo, hi, step):
    if hi < lo:
        lo, hi = hi, lo
    if step <= 0:
        return random.uniform(lo, hi)
    first = -(-lo // step)  # kleinstes Vielfaches >= lo
    last = hi // step
    if last < first:
        return lo
    return random.randint(int(first), int(last)) * step


def main():
    win = ge.Window(TITLE, width=320)
    axes = win.group("Achsen")
    row = axes.row()
    ax = row.checkbox("X", False)
    ay = row.checkbox("Y", True)
    az = row.checkbox("Z", False)
    rng = win.group("Winkel (Grad)")
    lo = rng.number("Von", 0, min=-360, max=360, decimals=1)
    hi = rng.number("Bis", 360, min=-360, max=360, decimals=1)
    step = rng.number("Raster", 0, min=0, max=360, decimals=1, tooltip="0 = stufenlos, z. B. 90 für 0/90/180/270")
    bar = win.footer()

    def rotate():
        flags = (ax.getValue(), ay.getValue(), az.getValue())
        if not any(flags):
            print("Bitte mindestens eine Achse wählen.")
            return
        selection = ge.getSelected()
        if not selection:
            print("Keine Objekte ausgewählt.")
            return
        a, b, s = lo.getValue(), hi.getValue(), step.getValue()
        for node in selection:
            rot = list(ge.getRotation(node))
            for i, on in enumerate(flags):
                if on:
                    rot[i] = random_angle(a, b, s)
            ge.setRotation(node, *rot)
        names = "".join(n for n, on in zip("XYZ", flags) if on)
        print(f"{len(selection)} Objekt(e) zufällig um {names} gedreht")

    bar.button("Zufällig drehen", rotate, primary=True)


main()
