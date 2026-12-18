"""Reihenfolge der T16-Aufnahmen gemäß Zeitstempel. Letzte Zeile ist mapUS."""
import sys
from pathlib import Path

import numpy as np

from compare_t15 import comparison_page, measure, pixels

ROOT = Path(__file__).resolve().parents[1] / "tests/T16_licht"
CENTERS = {"01_workLight": (598, 428), "02_frontLight": (594, 425),
           "03_backLight": (599, 427), "04_highBeam": (598, 425),
           "05_turnLight": (598, 427), "mapUS": (600, 427)}

def roughness(image, cx, cy, scale):
    """Slope changes along the unobstructed strip in front of the sphere."""
    w = round(9 * scale)
    rows = image[:, cx-w:cx+w].mean(axis=(1, 2))
    line = np.interp(cy + scale * np.arange(145, 383), np.arange(len(rows)), rows)
    filtered = np.convolve(line, np.ones(5) / 5, mode="valid")
    return np.abs(np.diff(filtered[::4], n=2)).mean()


if __name__ == "__main__":
    if "--html" in sys.argv:
        comparison_page(ROOT, CENTERS, current="Geglättete Lichtprofile",
                        previous="Vor der Anpassung", archive="vorher/")
    folder = ROOT / "vorher" if "--before" in sys.argv else ROOT
    errors = measure(folder, ROOT, CENTERS)
    if "--check" in sys.argv:
        assert errors[:-1, 0].max() < 6 and errors[:-1, 2].max() < 8, "IES zu weit vom GE entfernt"
        for name, (x, y) in CENTERS.items():
            if name == "mapUS":
                continue
            ge = roughness(pixels(ROOT / "ge" / (name+".png")), x, y, 1)
            be = roughness(pixels(folder / (name+"-BetterGE.png")), 971, 503, 769/849)
            print(f"{name} Steigungswechsel GE {ge:.3f}, Better GE {be:.3f}")
            assert be < ge, f"{name}: unruhiger Lichtverlauf"
