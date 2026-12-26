# Name: Random Rotation
# Description: Rotates the selected objects randomly around the chosen axes (range and step adjustable)
#
# Rebuild of the GE script “Random Rotation.lua” (Max) with a small window instead of hard-coded axes.
# As in the original, the angle of the chosen axes is replaced (local rotation), the others stay.
# “Step” > 0 only picks multiples of it (e.g. 90 → 0/90/180/270), 0 = continuous.

import random

import betterGE as ge

TITLE = "Random Rotation"


def random_angle(lo, hi, step):
    if hi < lo:
        lo, hi = hi, lo
    if step <= 0:
        return random.uniform(lo, hi)
    first = -(-lo // step)  # smallest multiple >= lo
    last = hi // step
    if last < first:
        return lo
    return random.randint(int(first), int(last)) * step


def main():
    win = ge.Window(TITLE, width=320)
    axes = win.group("Axes")
    row = axes.row()
    ax = row.checkbox("X", False)
    ay = row.checkbox("Y", True)
    az = row.checkbox("Z", False)
    rng = win.group("Angle (degrees)")
    lo = rng.number("From", 0, min=-360, max=360, decimals=1)
    hi = rng.number("To", 360, min=-360, max=360, decimals=1)
    step = rng.number("Step", 0, min=0, max=360, decimals=1, tooltip="0 = continuous, e.g. 90 for 0/90/180/270")
    bar = win.footer()

    def rotate():
        flags = (ax.getValue(), ay.getValue(), az.getValue())
        if not any(flags):
            print("Please choose at least one axis.")
            return
        selection = ge.getSelected()
        if not selection:
            print("No objects selected.")
            return
        a, b, s = lo.getValue(), hi.getValue(), step.getValue()
        for node in selection:
            rot = list(ge.getRotation(node))
            for i, on in enumerate(flags):
                if on:
                    rot[i] = random_angle(a, b, s)
            ge.setRotation(node, *rot)
        names = "".join(n for n, on in zip("XYZ", flags) if on)
        print(f"{len(selection)} object(s) rotated randomly around {names}")

    bar.button("Rotate randomly", rotate, primary=True)


main()
