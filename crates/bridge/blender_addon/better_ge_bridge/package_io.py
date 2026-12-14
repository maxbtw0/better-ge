"""Austauschpaket Better GE <-> Blender lesen und schreiben (Format: docs/format/blender-bridge.md)."""

import json
import os

import numpy as np

FORMAT = 1
_cache = {}


def read_manifest(pkg_dir):
    """Manifest eines Pakets (zwischengespeichert, bis sich die Datei ändert)."""
    path = os.path.join(pkg_dir, "manifest.json")
    mtime = os.path.getmtime(path)
    hit = _cache.get(path)
    if hit and hit[0] == mtime:
        return hit[1]
    with open(path, "r", encoding="utf-8") as f:
        man = json.load(f)
    if man.get("format") != FORMAT:
        raise RuntimeError("Paketformat %s wird nicht unterstützt (erwartet %s)" % (man.get("format"), FORMAT))
    _cache[path] = (mtime, man)
    return man


def read_arrays(pkg_dir, mesh_out):
    """Alle Puffer einer Mesh-Datei als numpy-Arrays (comps > 1: 2D)."""
    with open(os.path.join(pkg_dir, mesh_out["file"]), "rb") as f:
        buf = f.read()
    out = {}
    for s in mesh_out["sections"]:
        dt = np.float32 if s["dtype"] == "f32" else np.int32
        a = np.frombuffer(buf, dtype=dt, count=s["count"] * s["comps"], offset=s["offset"]).copy()
        out[s["name"]] = a.reshape(-1, s["comps"]) if s["comps"] > 1 else a
    return out


class BinWriter:
    def __init__(self):
        self.parts = []
        self.sections = []
        self.size = 0

    def add(self, name, arr, dtype):
        a = np.ascontiguousarray(arr, dtype=dtype)
        comps = a.shape[1] if a.ndim == 2 else 1
        count = a.shape[0] if a.ndim >= 1 else 0
        b = a.tobytes()
        self.sections.append({"name": name, "dtype": "f32" if dtype == np.float32 else "i32", "comps": comps, "count": count, "offset": self.size})
        self.parts.append(b)
        self.size += len(b)

    def f32(self, name, arr):
        self.add(name, arr, np.float32)

    def i32(self, name, arr):
        self.add(name, arr, np.int32)

    def write(self, path):
        with open(path, "wb") as f:
            for p in self.parts:
                f.write(p)


def next_seq(return_dir):
    os.makedirs(return_dir, exist_ok=True)
    seqs = [int(n) for n in os.listdir(return_dir) if n.isdigit()]
    return max(seqs, default=0) + 1


def write_return(return_dir, manifest, bins):
    """Schreibt return/<seq>/ (Manifest, Puffer, zuletzt die Marke 'done')."""
    seq = manifest["seq"]
    d = os.path.join(return_dir, str(seq))
    os.makedirs(d, exist_ok=True)
    for name, w in bins.items():
        w.write(os.path.join(d, name))
    with open(os.path.join(d, "manifest.json"), "w", encoding="utf-8") as f:
        json.dump(manifest, f)
    with open(os.path.join(d, "done"), "w") as f:
        f.write("ok")
    return d
