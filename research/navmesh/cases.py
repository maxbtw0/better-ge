"""Testgeometrie fuer die Navmesh-Erzeugung: jede Szene ist (Vertices, Dreiecke), Einheiten in Metern."""
import numpy as np


class Geo:
    def __init__(self):
        self.v, self.t = [], []

    def tri(self, *p):
        b = len(self.v)
        self.v += [tuple(map(float, q)) for q in p]
        self.t.append((b, b + 1, b + 2))
        return self

    def quad(self, a, b, c, d):
        return self.tri(a, b, c).tri(a, c, d)

    def floor(self, x0, z0, x1, z1, y=0.0, y1=None):
        """Flaeche mit Normale nach oben, y1 = Hoehe bei x1."""
        y1 = y if y1 is None else y1
        return self.quad((x0, y, z0), (x0, y, z1), (x1, y1, z1), (x1, y1, z0))

    def box(self, x0, y0, z0, x1, y1, z1):
        self.floor(x0, z0, x1, z1, y1)
        self.quad((x0, y0, z0), (x1, y0, z0), (x1, y0, z1), (x0, y0, z1))
        self.quad((x0, y0, z0), (x0, y1, z0), (x1, y1, z0), (x1, y0, z0))
        self.quad((x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1))
        self.quad((x0, y0, z0), (x0, y0, z1), (x0, y1, z1), (x0, y1, z0))
        self.quad((x1, y0, z0), (x1, y1, z0), (x1, y1, z1), (x1, y0, z1))
        return self

    def prism(self, cx, cz, r, n, y0, y1, phase=0.0):
        a = phase + np.arange(n) * 2 * np.pi / n
        p = [(cx + r * np.sin(t), cz + r * np.cos(t)) for t in a]
        for i in range(n):
            (ax, az), (bx, bz) = p[i], p[(i + 1) % n]
            self.tri((cx, y1, cz), (ax, y1, az), (bx, y1, bz))
            self.quad((ax, y0, az), (bx, y0, bz), (bx, y1, bz), (ax, y1, az))
        return self


def noise(seed, n, step, amp):
    rng = np.random.default_rng(seed)
    h = rng.uniform(-amp, amp, (n + 1, n + 1))
    g = Geo()
    for i in range(n):
        for j in range(n):
            p = lambda a, b: (a * step, h[a, b], b * step)
            g.quad(p(i, j), p(i, j + 1), p(i + 1, j + 1), p(i + 1, j))
    return g


def clutter(seed, size, count):
    rng = np.random.default_rng(seed)
    g = Geo().floor(0, 0, size, size)
    for _ in range(count):
        x, z = rng.uniform(0, size, 2)
        if rng.random() < 0.5:
            w, d = rng.uniform(0.2, 4, 2)
            g.box(x, -0.1, z, x + w, rng.uniform(0.05, 3), z + d)
        else:
            g.prism(x, z, rng.uniform(0.2, 2), int(rng.integers(3, 12)), -0.1, rng.uniform(0.1, 3), rng.uniform(0, 6))
    return g


def scenes():
    ramps = Geo()
    for k, deg in enumerate((10, 30, 40, 44, 44.9, 45.1, 46, 50, 60)):
        ramps.floor(0, k * 4, 5, k * 4 + 3, 0, 5 * np.tan(np.radians(deg)))
    steps = Geo().floor(0, 0, 4, 6)
    y = 0
    for k, h in enumerate((0.1, 0.2, 0.3, 0.39, 0.41, 0.5, 0.6, 0.8, 1.0)):
        y += h
        steps.box(4 + 3 * k, y - 5, 0, 7 + 3 * k, y, 6)
    islands = Geo()
    x = 0
    for s in (0.5, 0.8, 1, 1.3, 1.6, 2, 2.5, 3, 4, 6):
        islands.floor(x, 0, x + s + 0.4, s + 0.4)
        x += s + 2
    roofs = Geo().floor(0, 0, 30, 8)
    for k, h in enumerate((0.5, 1.0, 1.5, 1.8, 2.0, 2.2, 3.0)):
        roofs.box(1 + 4 * k, h, 2, 4 + 4 * k, h + 0.2, 6)
    barn = Geo().floor(-1, -1, 25, 13)
    for b in ((0, 0, 24, .2), (0, 11.8, 24, 12), (0, 0, .2, 12), (23.8, 0, 24, 5), (23.8, 7, 24, 12), (8, 0, 8.2, 9), (16, 4, 16.2, 12)):
        barn.box(b[0], 0, b[1], b[2], 3, b[3])
    return {
        "plane": Geo().floor(0, 0, 10, 10),
        "offset": Geo().floor(-3.37, 12.21, 8.94, 21.7, 1.234),
        "box": Geo().floor(0, 0, 12, 12).box(4, 0, 5, 7, 2, 8),
        "ramps": ramps, "steps": steps, "islands": islands, "roofs": roofs, "barn": barn,
        "disk": Geo().prism(5, 5, 6, 24, -1, 0),
        "noise1": noise(1, 20, 1.0, 0.25), "noise2": noise(2, 30, 0.9, 0.6), "noise3": noise(3, 40, 0.5, 0.15),
        "clutter1": clutter(1, 20, 12), "clutter2": clutter(2, 40, 60), "clutter3": clutter(3, 60, 150),
    }


# cellSize, cellHeight, agentHeight, agentRadius, agentMaxClimb, agentMaxSlope, minRegionSize, mergeRegionSize, maxEdgeLength, maxError
P0 = (0.15, 0.2, 2.0, 0.5, 0.4, 45.0, 8.0, 20.0, 12.0, 1.3)


def params():
    out = {"p0": P0}
    for name, i, v in (("cs3", 0, 0.3), ("ch1", 1, 0.1), ("h1", 2, 1.05), ("r0", 3, 0.0), ("r1", 3, 1.0), ("c9", 4, 0.9), ("sl20", 5, 20.0),
                       ("min0", 6, 0.0), ("min30", 6, 30.0), ("mrg0", 7, 0.0), ("mrg60", 7, 60.0), ("e0", 8, 0.0), ("e2", 8, 2.0),
                       ("e40", 8, 40.0), ("s0", 9, 0.1), ("s3", 9, 3.0)):
        p = list(P0)
        p[i] = v
        out[name] = tuple(p)
    return out
