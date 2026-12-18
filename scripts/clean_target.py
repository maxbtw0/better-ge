"""Entfernt den kompletten lokalen Cargo-Ordner inklusive temporärer Messdaten."""

import os
import shutil
import stat
from pathlib import Path


def retry_readonly(action, path, error):
    if (action not in (os.unlink, os.rmdir) or not isinstance(error[1], PermissionError)
            or Path(path).resolve() != Path(path)):
        raise error[1]
    os.chmod(path, stat.S_IWRITE)
    action(path)


def main():
    root = Path(__file__).resolve().parents[1]
    target = root / "target"
    if not target.exists():
        print("target ist bereits entfernt.")
        return
    if target.resolve() != target or not (root / "Cargo.toml").is_file():
        raise SystemExit(f"Unsicheres Ziel: {target}")
    if not (target / "CACHEDIR.TAG").is_file():
        raise SystemExit(f"Cargo-Cache-Markierung fehlt in {target}")

    before = shutil.disk_usage(root).free
    shutil.rmtree(target, onerror=retry_readonly)
    delta = shutil.disk_usage(root).free - before
    print(f"{target} entfernt. Freier Speicherplatz: {delta / 2**30:+.2f} GiB")


if __name__ == "__main__":
    main()
