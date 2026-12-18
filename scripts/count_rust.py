"""Zählt Rust-Codezeilen in crates/*/src ohne Kommentare, Leerzeilen und Tests."""

import re
from pathlib import Path

CRATES = Path(__file__).resolve().parents[1] / "crates"
# Separate Testmodule ohne einheitlichen Dateinamen.
TEST_FILES = {"bridge/src/testing.rs", "app/src/textures/catalog.rs",
              "app/src/textures/gallery.rs"}

# Literale vor der Klammerzählung maskieren, Zeilenumbrüche erhalten.
TOKENS = re.compile(r'''//[^\n]*|/\*.*?\*/|r([#]*)".*?"\1|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])' ''',
                    re.DOTALL | re.VERBOSE)
TEST = re.compile(r"^\s*#\s*\[\s*(?:cfg\s*\(\s*test\s*\)|test)\s*\]")


def mask(match):
    token = match.group()
    if token.startswith("/"):
        return " " + "\n" * token.count("\n")
    return "\n".join("x" if part.strip() else "" for part in token.split("\n"))


def count(source):
    lines = iter(TOKENS.sub(mask, source).splitlines())
    total = 0
    for line in lines:
        if not TEST.match(line):
            total += bool(line.strip())
            continue
        # Testmodul, Hilfsfunktion oder einzelne use-/mod-Anweisung.
        depth = 0
        while True:
            depth += line.count("{") - line.count("}")
            if depth == 0 and line.rstrip().endswith((";", "}")):
                break
            line = next(lines)
    return total


if __name__ == "__main__":
    total = 0
    for src in sorted(CRATES.glob("*/src")):
        subtotal = 0
        for path in src.rglob("*.rs"):
            if (path.relative_to(CRATES).as_posix() in TEST_FILES
                    or "tests" in path.relative_to(src).parts
                    or path.stem == "tests" or path.stem.endswith("_tests")):
                continue
            subtotal += count(path.read_text(encoding="utf-8"))
        print(f"{src.parent.name:15} {subtotal:7}")
        total += subtotal
    print(f"{'Gesamt':15} {total:7}")
