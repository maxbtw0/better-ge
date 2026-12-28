"""Zwei FS25-Shapes-Dateien lesen und einen Markdown-Bericht erstellen."""
import argparse
import hashlib
import struct
from pathlib import Path

import numpy as np

from i3dshapes import container, parse, write


def number(n):
    return f"{n:,}".replace(",", ".")


def inspect_file(raw):
    if len(raw) < 4:
        return "Header unvollständig", "–", "–"
    if raw[0] != 10 or raw[2] == 0:
        return "Leseprüfung nur für Version 10 mit Seed ungleich 0", "–", "–"
    try:
        sf = container.loads(raw)
    except (ValueError, struct.error) as exc:
        message = str(exc)
        if message.startswith("bad entity count "):
            message = f"Ungültige Objektanzahl ({message.split()[3]})"
        return message, "–", "–"

    rebuilt = "bytegleich" if container.dumps(sf) == raw else "abweichend"
    meshes = [e for e in sf.entities if e.type == 1]
    try:
        same = sum(write.write(parse.parse(e, sf.version)) == e.data for e in meshes)
        mesh_result = f"{same} von {len(meshes)} bytegleich" if meshes else "keine Meshes"
    except (EOFError, ValueError, struct.error, OverflowError) as exc:
        mesh_result = f"Lesefehler ({exc})"
    return f"{len(sf.entities)} Objekte gelesen", rebuilt, mesh_result


def report(path_a, path_b):
    a, b = path_a.read_bytes(), path_b.read_bytes()
    size = min(len(a), len(b))
    diff = np.frombuffer(a, np.uint8, size) != np.frombuffer(b, np.uint8, size)
    changed = np.count_nonzero(diff)
    extra = abs(len(a) - len(b))
    first = int(diff.argmax()) if changed else size
    status_a, container_a, meshes_a = inspect_file(a)
    status_b, container_b, meshes_b = inspect_file(b)
    lines = [
        "# Vergleich der Shapes-Dateien", "",
        f"- **A** `{path_a}`", f"- **B** `{path_b}`", "",
        "| Merkmal | A | B |", "|---|---|---|",
        f"| Größe in Bytes | {number(len(a))} | {number(len(b))} |",
        f"| Header in Hex | `{a[:4].hex(' ').upper()}` | `{b[:4].hex(' ').upper()}` |",
    ]
    if size >= 4 and a[0] == b[0] == 10:
        lines += [
            f"| Version | {a[0]} | {b[0]} |",
            f"| Seed | {a[2]} | {b[2]} |",
            f"| Zweites Byte (üblich ist 00) | {a[1]:02X} | {b[1]:02X} |",
        ]
    lines += [
        f"| Python-Reader | {status_a} | {status_b} |",
        f"| Container nach erneutem Schreiben im Speicher | {container_a} | {container_b} |",
        f"| Meshes nach erneutem Schreiben im Speicher | {meshes_a} | {meshes_b} |",
        "", "## Bytevergleich", "",
    ]
    if changed or extra:
        lines += [
            f"Die erste Abweichung liegt bei Offset {number(first)} (Zählung ab 0).",
            f"Von {number(size)} gemeinsamen Positionen stimmen {number(size - changed)} überein.",
            f"An {number(changed)} Positionen unterscheiden sich die Bytes.",
        ]
        if extra:
            lines.append(f"Datei {'A' if len(a) > len(b) else 'B'} ist {number(extra)} Bytes länger.")
    else:
        lines.append("Beide Dateien sind bytegleich.")
    lines += [
        "", "Der Vergleich prüft die gespeicherten Bytes an derselben Position. "
        "Verschiedene Seeds können auch bei gleicher Geometrie zu unterschiedlichen Bytes führen. "
        "Ein Lesefehler allein belegt weder einen absichtlichen Schutz noch eine Beschädigung.",
        "", "## SHA-256", "",
        f"- **A** `{hashlib.sha256(a).hexdigest()}`",
        f"- **B** `{hashlib.sha256(b).hexdigest()}`", "",
    ]
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("a", type=Path)
    parser.add_argument("b", type=Path)
    parser.add_argument("-o", "--output", type=Path, help="Neue Berichtsdatei (sonst Konsole)")
    args = parser.parse_args()
    try:
        result = report(args.a, args.b)
        if args.output:
            with args.output.open("x", encoding="utf-8") as file:
                file.write(result)
        else:
            print(result, end="")
    except OSError as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
