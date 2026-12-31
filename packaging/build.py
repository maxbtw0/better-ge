"""Baut die Release-EXE, das Blender-Add-on und den Installer nach `dist/`.

    py -3.12 packaging/build.py            alles
    py -3.12 packaging/build.py --addon    nur das Blender-Add-on

Der Installer ist die EXE aus `crates/setup` mit den angehängten Programmdateien (Format: `crates/setup/src/payload.rs`).

Das Python, das dieses Skript ausführt, wird als eingebettete Laufzeit in den Installer gepackt: Die EXE linkt
gegen `python3.dll` und würde auf einem Rechner ohne Python sonst gar nicht starten.
"""

import io
import lzma
import os
import re
import shlex
import struct
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from importlib.util import MAGIC_NUMBER
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
ADDON_SRC = ROOT / "crates/bridge/blender_addon"
ADDON = "better_ge_bridge"
SCRIPTS = ROOT / "crates/scripting/scripts"
PY_DIR = "betterGE-python"
LICENSE = ROOT / "LICENSE"
LICENSE_NAME = "Better-GE-LICENSE.txt"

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
    shutil.copy2(LICENSE, folder / ADDON / LICENSE_NAME)
    out = DIST / (ADDON + ".zip")
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for p in files:
            rel = p.relative_to(ADDON_SRC)
            if rel.parts[0] == ADDON:
                z.write(p, rel.as_posix())
        z.write(LICENSE, f"{ADDON}/{LICENSE_NAME}")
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


def stage_program(stage):
    """Inhalt des Programmordners."""
    shutil.copy2(ROOT / "target/release/betterGE.exe", stage / "betterGE.exe")
    shutil.copy2(LICENSE, stage / LICENSE_NAME)
    for f in find_dxc():
        shutil.copy2(f, stage / f.name)
    stage_python(stage)
    ignore = shutil.ignore_patterns("__pycache__")
    shutil.copytree(SCRIPTS, stage / "scripts", ignore=ignore)
    # Quellordner für den Installer, ZIP zum Nachinstallieren in Blender
    shutil.copytree(ADDON_SRC / ADDON, stage / "blender_addon" / ADDON, ignore=ignore)
    shutil.copy2(LICENSE, stage / "blender_addon" / ADDON / LICENSE_NAME)
    shutil.copy2(DIST / (ADDON + ".zip"), stage / "blender_addon")


def pack(stub, stage, out):
    """Hängt `stage` als tar.xz an den Installer an."""
    files = sorted(p for p in stage.rglob("*") if p.is_file())
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.GNU_FORMAT) as tar:
        for p in files:
            info = tarfile.TarInfo(p.relative_to(stage).as_posix())
            info.size = p.stat().st_size
            with p.open("rb") as f:
                tar.addfile(info, f)
    data = lzma.compress(raw.getvalue(), preset=9)
    size = sum(p.stat().st_size for p in files)
    out.write_bytes(stub.read_bytes() + data + struct.pack("<QQ", len(data), size) + b"BGESETUP")


def release_env():
    """Use stable source paths in compiler-generated strings in the packaged executables."""
    env = os.environ.copy()
    flags = env.get("CARGO_ENCODED_RUSTFLAGS")
    flags = list(filter(None, flags.split("\x1f"))) if flags is not None else env.get("RUSTFLAGS", "").split()
    home = Path.home().resolve()
    cargo_home = Path(env.get("CARGO_HOME", home / ".cargo")).resolve()
    sysroot = Path(subprocess.check_output([env.get("RUSTC", "rustc"), "--print", "sysroot"], text=True).strip()).resolve()
    for source, target in ((home, "/user"), (cargo_home, "/cargo"), (sysroot, "/rust"), (ROOT, "/better-ge")):
        for spelling in dict.fromkeys((str(source), source.as_posix())):
            flags.append(f"--remap-path-prefix={spelling}={target}")
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)

    # MSVC puts paths from C/C++ assertions into the binary, including wide strings.
    native_flags = ["/FC", *(f"/d1trimfile:{path}" for path in (ROOT, cargo_home, sysroot, home))]
    env["CC_SHELL_ESCAPED_FLAGS"] = "1"
    for name in ("CFLAGS", "CXXFLAGS"):
        env[name] = " ".join((env.get(name, ""), shlex.join(native_flags))).strip()
    return env


def check_build_paths(binary):
    data = binary.read_bytes().lower()
    for path in (Path.home().resolve(), ROOT):
        for spelling in (str(path), path.as_posix()):
            if any(spelling.encode(encoding).lower() in data for encoding in ("utf-8", "utf-16-le")):
                sys.exit(f"{binary.name}: an absolute local path is still embedded in the binary")


def build_installer():
    # Getrennt bauen, sonst mischt cargo die Features beider Programme.
    env = release_env()
    for crate in ("app", "setup"):
        subprocess.run(["cargo", "build", "--release", "-p", crate], cwd=ROOT, env=env, check=True)
    for name in ("betterGE.exe", "betterGE-Setup.exe"):
        check_build_paths(ROOT / "target/release" / name)
    shutil.copy2(ROOT / "target/release/betterGE.exe", DIST / "betterGE.exe")
    shutil.copy2(LICENSE, DIST / LICENSE_NAME)
    out = DIST / "betterGE-Setup.exe"
    with tempfile.TemporaryDirectory(prefix="betterGE-", dir=DIST) as tmp:
        stage = Path(tmp)
        stage_program(stage)
        pack(ROOT / "target/release/betterGE-Setup.exe", stage, out)
    print("Installer: %s (%.1f MB)" % (out, out.stat().st_size / 1e6))


if __name__ == "__main__":
    DIST.mkdir(exist_ok=True)
    build_addon()
    if "--addon" not in sys.argv[1:]:
        build_installer()
