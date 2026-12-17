"""Baut die Release-EXE, das Blender-Add-on und den Installer nach `dist/`.

    py -3.12 packaging/build.py            alles
    py -3.12 packaging/build.py --addon    nur das Blender-Add-on

Das Python, das dieses Skript ausführt, wird als eingebettete Laufzeit in den Installer gepackt: Die EXE linkt
gegen `python3.dll` und würde auf einem Rechner ohne Python sonst gar nicht starten.
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from importlib.util import MAGIC_NUMBER
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
ADDON_SRC = ROOT / "crates/bridge/blender_addon"
ADDON = "better_ge_bridge"
# Name bewusst eindeutig: Der Deinstaller löscht diesen Ordner rekursiv.
PY_DIR = "betterGE-python"

# Teile der Standardbibliothek, die in einem eingebetteten Python nichts nützen.
LIB_SKIP = {"__pycache__", "site-packages", "test", "idlelib", "tkinter", "turtledemo", "ensurepip", "venv", "lib2to3"}
DLL_SKIP = re.compile(r"^(_test|_ctypes_test|_tkinter|_msi|tcl|tk|zlib1)", re.I)


def build_addon():
    """`dist/better_ge_bridge.zip` (in Blender installierbar) und `dist/blender_addon/` (Quellordner mit Startskript)."""
    files = sorted(p for p in ADDON_SRC.rglob("*") if p.is_file() and "__pycache__" not in p.parts)
    folder = DIST / "blender_addon"
    if folder.exists():
        shutil.rmtree(folder)
    for p in files:
        dst = folder / p.relative_to(ADDON_SRC)
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(p, dst)
    out = DIST / (ADDON + ".zip")
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for p in files:
            rel = p.relative_to(ADDON_SRC)
            if rel.parts[0] == ADDON:
                z.write(p, rel.as_posix())
    print("Add-on:", out, "und", folder)


def stage_python(stage):
    """Eingebettete Laufzeit wie im „embeddable package“: DLLs neben der EXE, Bibliothek in `PY_DIR`."""
    if sys.version_info < (3, 12) or sys.maxsize < 2**32:
        sys.exit("Bitte mit einem 64-Bit-Python ab 3.12 starten (py -3.12 packaging/build.py)")
    base = Path(sys.base_prefix)
    tag = "python%d%d" % sys.version_info[:2]
    for name in ("python3.dll", tag + ".dll", "vcruntime140.dll", "vcruntime140_1.dll"):
        shutil.copy2(base / name, stage / name)
    py = stage / PY_DIR
    py.mkdir()
    shutil.copy2(base / "LICENSE.txt", py / "PYTHON-LICENSE.txt")
    for p in (base / "DLLs").iterdir():
        if p.suffix.lower() in (".pyd", ".dll") and not DLL_SKIP.match(p.name):
            shutil.copy2(p, py / p.name)
    lib = base / "Lib"
    with zipfile.ZipFile(py / (tag + ".zip"), "w", zipfile.ZIP_DEFLATED) as z:
        for d, dirs, names in os.walk(lib):
            dirs[:] = sorted(n for n in dirs if n not in LIB_SKIP)
            for n in sorted(names):
                p = Path(d) / n
                rel = p.relative_to(lib).as_posix()
                if p.suffix == ".py":
                    z.writestr(rel + "c", compile_pyc(p, rel))
                elif p.suffix not in (".pyc", ".exe"):
                    z.write(p, rel)
    # `._pth` neben der DLL: feste Suchpfade, unabhängig von PYTHONHOME/PYTHONPATH und installierten Pythons.
    (stage / (tag + "._pth")).write_text("%s\\%s.zip\n%s\n" % (PY_DIR, tag, PY_DIR), encoding="ascii")
    return tag


def compile_pyc(path, rel):
    """Bytecode mit „unchecked hash“-Kopf (PEP 552): kein Zeitstempelvergleich, keine Pfade dieses Rechners."""
    import marshal

    code = compile(path.read_bytes(), rel, "exec", dont_inherit=True)
    return MAGIC_NUMBER + (1).to_bytes(4, "little") + b"\0" * 8 + marshal.dumps(code)


def find_dxc():
    """DXC aus dem weitergabefähigen Teil des Windows SDK (wgpu 29 verlangt mind. v1.8.2502)."""
    d = Path(os.environ["ProgramFiles(x86)"]) / "Windows Kits/10/Redist/D3D/x64"
    files = [d / "dxcompiler.dll", d / "dxil.dll"]
    missing = [str(f) for f in files if not f.is_file()]
    if missing:
        sys.exit("DXC fehlt (Windows SDK installieren): " + ", ".join(missing))
    return files


def find_makensis():
    found = shutil.which("makensis")
    candidates = [Path(found)] if found else []
    candidates.append(Path(os.environ["ProgramFiles(x86)"]) / "NSIS/makensis.exe")
    candidates += sorted((Path(os.environ["LOCALAPPDATA"]) / "tauri").glob("NSIS*/makensis.exe"), reverse=True)
    for c in candidates:
        if c.is_file():
            return c
    sys.exit("makensis nicht gefunden (NSIS 3 installieren: winget install NSIS.NSIS)")


def version():
    v = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M).group(1)
    rev = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, capture_output=True, text=True, check=True)
    return v, rev.stdout.strip()


def build_installer():
    subprocess.run(["cargo", "build", "--release", "-p", "app"], cwd=ROOT, check=True)
    exe = ROOT / "target/release/betterGE.exe"
    shutil.copy2(exe, DIST / "betterGE.exe")
    ver, rev = version()
    out = DIST / "betterGE-Setup.exe"
    with tempfile.TemporaryDirectory(prefix="betterGE-") as tmp:
        stage = Path(tmp)
        shutil.copy2(exe, stage / "betterGE.exe")
        for f in find_dxc():
            shutil.copy2(f, stage / f.name)
        tag = stage_python(stage)
        defines = {"VERSION": ver, "REVISION": rev, "STAGE": stage, "OUT": out, "PYTAG": tag, "PYDIR": PY_DIR}
        args = ["/D%s=%s" % kv for kv in defines.items()]
        subprocess.run([str(find_makensis()), "/V2", "/WX", *args, str(ROOT / "packaging/installer.nsi")], check=True)
    print("Installer: %s (%.1f MB)" % (out, out.stat().st_size / 1e6))


if __name__ == "__main__":
    DIST.mkdir(exist_ok=True)
    build_addon()
    if "--addon" not in sys.argv[1:]:
        build_installer()
