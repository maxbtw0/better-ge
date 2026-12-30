"""Vergleicht die Ladezeit von Better GE und GIANTS Editor mit derselben Uhr: Programmstart bis zum fertigen Bild.

Beide Programme öffnen dieselbe I3D in einem neuen Prozess. Etwa zehnmal je Sekunde wird das Fenster fotografiert.
Als fertig gilt der Zeitpunkt, ab dem sich das Bild bis zum Ende nicht mehr sichtbar ändert. Die Reihenfolge wechselt je Runde.

Aufruf (Repo-Root): python scripts/bench_load.py DATEI.i3d RUNDEN SEKUNDEN ERGEBNIS.json [bge|ge]
SEKUNDEN = Beobachtungszeit je Start, muss deutlich länger als das Laden sein. Bilder landen neben ERGEBNIS.json.
"""
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time

import numpy as np

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path[:0] = [os.path.join(ROOT, "research"), os.path.join(ROOT, "research", "navmesh")]
import run_ge as ge  # noqa: E402
from ge_shot import grab  # noqa: E402

# Anteil deutlich geänderter Bildpunkte der 3D-Ansicht, ab dem zwei Bilder als verschieden gelten (Rauschen, Wasser)
CHANGED = 0.01
# 3D-Ansicht als Anteil des Fensters (links, oben, rechts, unten) beim Fensterlayout des Testrechners
VIEW = {"ge": (0.245, 0.09, 0.70, 0.66), "bge": (0.28, 0.19, 0.77, 0.71)}


def small(img, kind):
    l, t, r, b = (int(v * s) for v, s in zip(VIEW[kind], img.size * 2))
    img = img.crop((l, t, r, b))
    return np.asarray(img.convert("RGB").resize((img.width // 4, img.height // 4)), dtype=np.int16)


def change(a, b):
    return 1.0 if a.shape != b.shape else float((np.abs(a - b).max(2) > 24).mean())


def run(kind, scene, seconds, shot):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        if kind == "ge":
            cfg = os.path.join(tmp, "editor.xml")
            open(cfg, "w", encoding="utf-8").write(open(os.path.join(ge.PROFILE, "editor.xml"), encoding="utf-8-sig").read())
            args = [ge.GE, scene, "-configXML", cfg, "-noVersionSelection", "-supressChangelog"]
        else:
            args = [os.path.join(ROOT, "dist", "betterGE.exe"), "--background", "--bench", str(seconds * 2), scene]
        si = subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW, wShowWindow=4)
        err = open(os.path.join(tmp, "err.txt"), "wb")
        start = time.perf_counter()
        p = subprocess.Popen(args, cwd=os.path.dirname(args[0]), startupinfo=si, stderr=err, stdout=err)
        frames, last = [], None
        try:
            while (now := time.perf_counter() - start) < seconds and p.poll() is None:
                wins = [w[0] for w in ge.windows(p.pid) if w[3]]
                imgs = [i for i in map(grab, wins) if i.width > 600 and i.height > 400]
                if imgs:
                    last = max(imgs, key=lambda i: i.width * i.height)
                    frames.append((now, small(last, kind)))
                time.sleep(max(0, 0.1 - (time.perf_counter() - start - now)))
            assert p.poll() is None, "Programm vorzeitig beendet"
        finally:
            if p.poll() is None:
                p.kill()
                p.wait()
            err.close()
        report = open(os.path.join(tmp, "err.txt"), encoding="utf-8", errors="replace").read()
    last.save(shot)
    end = frames[-1][1]
    ready = 0
    for i, (_, f) in enumerate(frames):
        if change(f, end) > CHANGED:
            ready = i + 1
    log = [x for x in report.splitlines() if x.startswith("Start until")]
    # Better GE meldet selbst, wann alles geladen ist. Es zählt der spätere Zeitpunkt.
    internal = max((int(x.split(":")[1].split()[0]) / 1000 for x in log), default=0)
    first = next((t for t, f in frames if f.std() > 3), None)
    return {"kind": kind, "window": first, "visible": frames[ready][0], "ready": max(frames[ready][0], internal), "frames": len(frames), "size": last.size,
            "steps": [(round(t, 1), round(change(f, end), 3)) for t, f in frames[::5]], "log": log}


def main():
    scene, rounds, seconds, out = os.path.abspath(sys.argv[1]), int(sys.argv[2]), float(sys.argv[3]), sys.argv[4]
    kinds = sys.argv[5:] or ["bge", "ge"]
    runs = []
    for n in range(rounds):
        for kind in kinds if n % 2 == 0 else kinds[::-1]:
            r = run(kind, scene, seconds, f"{os.path.splitext(out)[0]}_{kind}.png")
            runs.append(r)
            print(kind, f"fertig {r['ready']:.2f} s", r["log"][-1:], flush=True)
            time.sleep(1)
    old = json.load(open(out)) if os.path.exists(out) else []
    json.dump(old + runs, open(out, "w"), indent=1)
    for kind in kinds:
        v = [r["ready"] for r in old + runs if r["kind"] == kind]
        print(kind, f"Median {statistics.median(v):.2f} s, {min(v):.2f} bis {max(v):.2f}, {len(v)} Läufe")


if __name__ == "__main__":
    main()
