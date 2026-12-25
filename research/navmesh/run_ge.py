"""Laesst den GIANTS Editor nav.lua auf nav.i3d ausfuehren und speichert danach (Menuebefehl per Nachricht, ohne Fokus).

Aufruf: python research/navmesh/run_ge.py ORDNER [Sekunden]. Nutzt eine Kopie der editor.xml, die Einstellungen bleiben unberuehrt.
"""
import ctypes
import os
import subprocess
import sys
import time
from ctypes import wintypes

GE = r"C:\Program Files\GIANTS Software\GIANTS_Editor_10.0.14\editor.exe"
PROFILE = os.path.join(os.environ["LOCALAPPDATA"], "GIANTS Editor 64bit 10.0.14")
u = ctypes.WinDLL("user32")
u.GetMenu.restype = u.GetSubMenu.restype = ctypes.c_void_p
u.GetMenu.argtypes = [wintypes.HWND]
u.GetSubMenu.argtypes = [ctypes.c_void_p, ctypes.c_int]
u.GetMenuItemCount.argtypes = [ctypes.c_void_p]
u.GetMenuItemID.argtypes = [ctypes.c_void_p, ctypes.c_int]
u.GetMenuStringW.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_wchar_p, ctypes.c_int, ctypes.c_uint]
u.PostMessageW.argtypes = [wintypes.HWND, ctypes.c_uint, ctypes.c_size_t, ctypes.c_ssize_t]


def windows(pid):
    out = []

    @ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)
    def cb(h, _):
        p = wintypes.DWORD()
        u.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value == pid:
            t, c = ctypes.create_unicode_buffer(300), ctypes.create_unicode_buffer(100)
            u.GetWindowTextW(h, t, 300)
            u.GetClassNameW(h, c, 100)
            out.append((h, t.value, c.value, bool(u.IsWindowVisible(h))))
        return True
    u.EnumWindows(cb, 0)
    return out


def menu_items(menu, path=""):
    for i in range(max(u.GetMenuItemCount(menu), 0)):
        s = ctypes.create_unicode_buffer(200)
        u.GetMenuStringW(menu, i, s, 200, 0x400)
        sub = u.GetSubMenu(menu, i)
        if sub:
            yield from menu_items(sub, path + s.value + ">")
        else:
            yield path + s.value, u.GetMenuItemID(menu, i)


def main():
    folder = os.path.abspath(sys.argv[1])
    limit = float(sys.argv[2]) if len(sys.argv) > 2 else 25
    scene, log = os.path.join(folder, "nav.i3d"), os.path.join(PROFILE, "editor_log.txt")
    cfg = os.path.join(folder, "editor.xml")
    xml = open(os.path.join(PROFILE, "editor.xml"), encoding="utf-8-sig").read()
    open(cfg, "w", encoding="utf-8").write(xml)
    before, t0 = os.path.getmtime(scene), time.time()
    lua = os.path.join(folder, "nav.lua").replace("\\", "/")
    si = subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW, wShowWindow=4)
    p = subprocess.Popen([GE, scene, "-configXML", cfg, "-noVersionSelection", "-supressChangelog", "-runScriptCode", f"source('{lua}')"],
                         cwd=os.path.dirname(GE), startupinfo=si)
    text, sent = "", False
    try:
        while time.time() - t0 < limit and p.poll() is None:
            time.sleep(0.3)
            if os.path.getmtime(log) >= t0 - 1:
                text = open(log, encoding="latin-1").read()
            if "NAVDONE" in text and not sent:
                time.sleep(1)
                for h, title, cls, vis in windows(p.pid):
                    m = u.GetMenu(h)
                    for name, cid in menu_items(m) if m else ():
                        if name.replace("&", "").split("\t")[0].split(">")[-1] in ("Speichern", "Save"):
                            print("Speichern:", name, cid, flush=True)
                            u.PostMessageW(h, 0x111, cid, 0)
                            sent = True
                if not sent:
                    print("kein Speichern-Menue", windows(p.pid))
                    break
            if sent and os.path.getmtime(scene) != before:
                time.sleep(1.5)
                break
        print("Fenster:", [w[1] for w in windows(p.pid) if w[3]])
        print("gespeichert:", os.path.getmtime(scene) != before, f"{time.time() - t0:.1f} s", "exit", p.poll())
        if not sent:
            print([w for w in windows(p.pid) if w[3]])
    finally:
        if p.poll() is None:
            p.kill()
    open(os.path.join(folder, "log.txt"), "w", encoding="utf-8").write(text)


if __name__ == "__main__":
    main()
