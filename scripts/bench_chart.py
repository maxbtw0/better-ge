"""Zeichnet docs/images/ladezeiten.svg aus den Ergebnissen von scripts/bench_load.py.

Aufruf (Repo-Root): python scripts/bench_chart.py "700 Vario=vario.json" "US-Map=map.json"
"""
import json
import statistics
import sys

W, LEFT, RIGHT, BAR, GAP = 960, 176, 800, 30, 10
NAMES = {"bge": "Better GE", "ge": "GIANTS Editor"}


def de(v, n=1):
    return f"{v:.{n}f}".replace(".", ",")


def main():
    data = []
    for arg in sys.argv[1:]:
        name, path = arg.split("=", 1)
        runs = json.load(open(path))
        data.append((name, {k: [r["ready"] for r in runs if r["kind"] == k] for k in NAMES}))
    top = max(statistics.median(v) for _, d in data for v in d.values())
    y, body, alt = 122, [], []
    for name, d in data:
        med = {k: statistics.median(v) for k, v in d.items()}
        factor = de(med["ge"] / med["bge"])
        alt.append(f"{name}: Better GE {de(med['bge'])} Sekunden, GIANTS Editor {de(med['ge'])} Sekunden.")
        body.append(f'<text x="32" y="{y}" font-size="20" font-weight="600" fill="#f4f6f8">{name}</text>')
        body.append(f'<text x="928" y="{y}" font-size="20" font-weight="600" fill="#b3e02d" text-anchor="end">{factor}× so schnell</text>')
        y += 16
        for k, label in NAMES.items():
            w = max(4, (RIGHT - LEFT) * med[k] / top)
            fill, ink = ("#b3e02d", "#f4f6f8") if k == "bge" else ("#5d6873", "#b4bec8")
            mid = y + BAR / 2 + 6
            body.append(f'<text x="32" y="{mid:g}" font-size="16" fill="{ink}">{label}</text>')
            body.append(f'<path d="M{LEFT} {y}h{w - 4:.1f}a4 4 0 0 1 4 4v{BAR - 8}a4 4 0 0 1 -4 4h-{w - 4:.1f}z" fill="{fill}"/>')
            body.append(f'<text x="{LEFT + w + 12:.1f}" y="{mid:g}" font-size="17" font-weight="600" fill="{ink}">{de(med[k])} s</text>')
            y += BAR + GAP
        y += 44
    h = y - 6
    runs = ", ".join(f"{n} {len(d['bge'])} Läufe" for n, d in data)
    svg = f'''<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{h}" viewBox="0 0 {W} {h}" role="img" aria-labelledby="t d">
<title id="t">Vom Programmstart bis zum fertigen Bild</title>
<desc id="d">{" ".join(alt)}</desc>
<rect width="{W}" height="{h}" rx="14" fill="#1b1f24"/>
<g font-family="Segoe UI, system-ui, sans-serif">
<text x="32" y="46" font-size="24" font-weight="600" fill="#f4f6f8">Vom Programmstart bis zum fertigen Bild</text>
<text x="32" y="70" font-size="15" fill="#98a3ae">Sekunden, kürzer ist besser</text>
{chr(10).join(body)}
<text x="32" y="{h - 20}" font-size="14" fill="#98a3ae">Median, {runs} je Programm. GIANTS Editor 10.0.14, i5-12600KF, RTX 3070.</text>
</g>
</svg>
'''
    open("docs/images/ladezeiten.svg", "w", encoding="utf-8", newline="\n").write(svg)


if __name__ == "__main__":
    main()
