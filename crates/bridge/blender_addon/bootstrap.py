"""Von Better GE gestartet: blender --python bootstrap.py -- --bge-package <ordner>

Lädt das mitgelieferte Add-on (ersetzt eine evtl. installierte ältere Fassung für diese Sitzung) und öffnet das Paket.
"""

import importlib
import os
import sys

import bpy

MOD = "better_ge_bridge"
HERE = os.path.dirname(os.path.abspath(__file__))


def _args():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    if "--bge-package" in argv:
        i = argv.index("--bge-package")
        if i + 1 < len(argv):
            return argv[i + 1]
    return None


def load_addon():
    old = sys.modules.get(MOD)
    if old is not None:
        try:
            old.unregister()
        except Exception:
            pass
        for k in [k for k in sys.modules if k == MOD or k.startswith(MOD + ".")]:
            del sys.modules[k]
    if HERE not in sys.path:
        sys.path.insert(0, HERE)
    mod = importlib.import_module(MOD)
    mod.register()
    return mod


def main():
    mod = load_addon()
    pkg = _args()
    if not pkg:
        return
    if bpy.app.background:
        mod.build.open_package(pkg)
        return

    def later():
        try:
            mod.build.open_package(pkg)
        except Exception as e:
            import traceback
            traceback.print_exc()
            print("Better GE: Paket nicht geöffnet: %s" % e)
        return None

    bpy.app.timers.register(later, first_interval=0.2)


main()
