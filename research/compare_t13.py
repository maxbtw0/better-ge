"""T13, --camera 577.09100342,75.27999878,-449.3270874,-179.794658,-2.95462
Aufruf: python research/compare_t13.py GE.png BetterGE.png [x y breite hoehe]
GE: Referenz 1857x992, Better GE: Viewport ohne UI oder Ausschnitt angeben.
"""
import sys
import numpy as np
from PIL import Image

ge, bg = [np.asarray(Image.open(p).convert("RGB")) for p in sys.argv[1:3]]
if len(sys.argv) > 3:
    x, y, w, h = map(int, sys.argv[3:])
    bg = bg[y:y+h, x:x+w]
assert ge.shape[:2] == (992, 1857)
failed = []
for name, box, limit in [
    ("Gras nah", (890, 820, 1020, 960), 12),
    ("Gras mittel", (905, 608, 964, 695), 12),
    ("Gras hinten", (881, 496, 921, 531), 15),
    ("Krone rechts", (1120, 349, 1320, 450), 16),
    ("Baumreihe", (710, 430, 890, 465), 16),
    ("Wald links", (145, 413, 270, 460), 24),
]:
    def mean(img):
        scale = img.shape[0] / ge.shape[0]
        offset = (img.shape[1] - ge.shape[1] * scale) / 2
        l, t, r, b = np.rint(np.array(box) * scale + [offset, 0, offset, 0]).astype(int)
        assert 0 <= l < r <= img.shape[1], "Viewport zu schmal"
        return img[t:b, l:r].mean((0, 1))

    a, b = mean(ge), mean(bg)
    error = np.abs(a - b).mean()
    print(name, a.round(), b.round(), round(error, 1))
    if error > limit:
        failed.append(name)
assert not failed, failed
