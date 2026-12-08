"""Serializers - inverse of parse.py. Padding bytes are written as zero."""
import struct
import numpy as np
from .parse import (OPT_NORMALS, OPT_UV1, OPT_UV2, OPT_UV3, OPT_UV4, OPT_COLOR, OPT_SKIN,
                    OPT_TANGENTS, OPT_SINGLE_BLEND, OPT_GENERIC)


class W:
    def __init__(self):
        self.b = bytearray()

    def raw(self, x): self.b += x
    def u16(self, v): self.b += struct.pack("<H", v)
    def i32(self, v): self.b += struct.pack("<i", v)
    def u32(self, v): self.b += struct.pack("<I", v)
    def f32(self, v): self.b += struct.pack("<f", v)
    def arr(self, a, dtype): self.b += np.ascontiguousarray(a, dtype=dtype).tobytes()

    def align(self, n=4):
        while len(self.b) % n:
            self.b.append(0)


def part_header(w, name, id_):
    nb = name.encode("latin-1")
    w.i32(len(nb)); w.raw(nb); w.align(4); w.u32(id_)


def write_shape(s) -> bytes:
    w = W()
    part_header(w, s["name"], s["id"])
    opts = s["opts"]
    if s["etype"] != 5:
        for v in s["bv"]: w.f32(v)
    w.u32(len(s["indices"])); w.u32(len(s["subsets"])); w.u32(len(s["pos"])); w.u32(opts)
    if s["vtxCompression"] is not None: w.f32(s["vtxCompression"])
    for sub in s["subsets"]:
        for k in ("firstVertex", "numVertices", "firstIndex", "numIndices"): w.u32(sub[k])
        for d in sub["uvDensity"]: w.f32(d)
    for n in s["materialSlots"]:
        nb = n.encode("latin-1"); w.u16(len(nb)); w.raw(nb); w.align(2)
    w.align(4)
    w.arr(s["indices"], "<u4" if len(s["pos"]) > 0x10000 else "<u2")
    w.align(4)
    w.arr(s["pos"], "<f4")
    if opts & OPT_NORMALS: w.arr(s["normals"], "<f4")
    if opts & OPT_TANGENTS: w.arr(s["tangents"], "<f4")
    for i, b in enumerate((OPT_UV1, OPT_UV2, OPT_UV3, OPT_UV4)):
        if opts & b: w.arr(s[f"uv{i}"], "<f4")
    if opts & OPT_COLOR: w.arr(s["color"], "<f4")
    if opts & OPT_SKIN:
        if not opts & OPT_SINGLE_BLEND: w.arr(s["blendW"], "<f4")
        w.arr(s["blendIdx"], "u1")
    if opts & OPT_GENERIC: w.arr(s["generic"], "<f4")
    for a in ([] if s["attachments"] is None else [None]):
        w.u32(len(s["attachments"]))
    for a in (s["attachments"] or []):
        w.u32(a["flags"])
        if a["flags"] & 4:
            for v in a["floats"]: w.f32(v)
        w.i32(len(a["data"])); w.raw(a["data"])
    w.raw(s["tail"])
    return bytes(w.b)


def write_spline(s) -> bytes:
    w = W()
    part_header(w, s["name"], s["id"])
    w.u32(s["flags1"]); w.u32(len(s["points"])); w.arr(s["points"], "<f4")
    if s["flags2"] is not None: w.u32(s["flags2"])
    w.raw(s["tail"])
    return bytes(w.b)


def write_navmesh(s) -> bytes:
    w = W()
    part_header(w, s["name"], s["id"])
    w.f32(s["cellSize"]); w.f32(s["cellHeight"])
    for v in (*s["bbMin"], *s["bbMax"]): w.f32(v)
    w.u32(len(s["verts"])); w.u32(len(s["polys"])); w.u32(s["numPolyVerts"])
    w.arr(s["verts"], "<f4")
    for idx, nb in s["polys"]:
        w.u32(len(idx)); w.arr(idx, "<u2"); w.arr(nb, "<u2")
    w.raw(s["tail"])
    return bytes(w.b)


def write_raw(s) -> bytes:
    w = W()
    part_header(w, s["name"], s["id"])
    w.raw(s["tail"])
    return bytes(w.b)


def write(s) -> bytes:
    return {"shape": write_shape, "spline": write_spline, "navmesh": write_navmesh}.get(s["kind"], write_raw)(s)
