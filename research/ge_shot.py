"""Fotografiert eine Map im GIANTS Editor von oben: startet ihn ohne Fokus, stellt die Kamera, speichert das Fensterbild und
beendet genau diesen Prozess wieder. Die Einstellungen bleiben unberuehrt (Kopie der editor.xml), gespeichert wird nichts.

Aufruf (Repo-Root): python research/ge_shot.py MAP.i3d BILD.png X Y Z    (Y = Kamerahoehe, dauert etwa 45 s)
"""
import ctypes
import os
import subprocess
import sys
import tempfile
import time
from ctypes import wintypes

from PIL import Image

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "navmesh"))
import run_ge as ge

u, g = ctypes.WinDLL("user32"), ctypes.WinDLL("gdi32")
u.SetProcessDPIAware()
for f in (u.GetWindowDC, g.CreateCompatibleDC, g.CreateCompatibleBitmap, g.SelectObject):
    f.restype = ctypes.c_void_p
ptr = ctypes.c_void_p


class Header(ctypes.Structure):
    _fields_ = [("size", ctypes.c_uint32), ("w", ctypes.c_int32), ("h", ctypes.c_int32), ("planes", ctypes.c_uint16), ("bits", ctypes.c_uint16)] + [(n, ctypes.c_uint32) for n in "abcdef"]


def grab(hwnd):
    r = wintypes.RECT()
    u.GetWindowRect(wintypes.HWND(hwnd), ctypes.byref(r))
    w, h = r.right - r.left, r.bottom - r.top
    dc = u.GetWindowDC(wintypes.HWND(hwnd))
    mem = g.CreateCompatibleDC(ptr(dc))
    bmp = g.CreateCompatibleBitmap(ptr(dc), w, h)
    old = g.SelectObject(ptr(mem), ptr(bmp))
    u.PrintWindow(wintypes.HWND(hwnd), ptr(mem), 2)
    head, buf = Header(40, w, -h, 1, 32), ctypes.create_string_buffer(w * h * 4)
    g.GetDIBits(ptr(mem), ptr(bmp), 0, h, buf, ctypes.byref(head), 0)
    g.SelectObject(ptr(mem), ptr(old))
    g.DeleteObject(ptr(bmp))
    g.DeleteDC(ptr(mem))
    u.ReleaseDC(wintypes.HWND(hwnd), ptr(dc))
    return Image.frombuffer("RGB", (w, h), buf, "raw", "BGRX", 0, 1)


def main():
    scene, out, (x, y, z) = os.path.abspath(sys.argv[1]), sys.argv[2], map(float, sys.argv[3:6])
    log, start, ready = os.path.join(ge.PROFILE, "editor_log.txt"), time.time(), None
    with tempfile.TemporaryDirectory() as tmp:
        cfg, lua = os.path.join(tmp, "editor.xml"), os.path.join(tmp, "cam.lua").replace("\\", "/")
        open(cfg, "w", encoding="utf-8").write(open(os.path.join(ge.PROFILE, "editor.xml"), encoding="utf-8-sig").read())
        open(lua, "w").write(f"local c = getCamera() setTranslation(c, {x}, {y}, {z}) setRotation(c, math.rad(-89.9), 0, 0) print('SHOTREADY')")
        si = subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW, wShowWindow=4)
        p = subprocess.Popen([ge.GE, scene, "-configXML", cfg, "-noVersionSelection", "-supressChangelog", "-runScriptCode", f"source('{lua}')"], cwd=os.path.dirname(ge.GE), startupinfo=si)
        try:
            while time.time() - start < 120 and p.poll() is None:
                time.sleep(0.5)
                if ready is None and os.path.getmtime(log) >= start - 1 and "SHOTREADY" in open(log, encoding="latin-1").read():
                    ready = time.time()
                # Texturen und Decals laden nach
                if ready and time.time() - ready > 9:
                    max((grab(w[0]) for w in ge.windows(p.pid) if w[3]), key=lambda i: i.size[0]).save(out)
                    return print("gespeichert:", out)
            sys.exit("GE wurde nicht fertig")
        finally:
            if p.poll() is None:
                p.kill()
                p.wait()


if __name__ == "__main__":
    main()
