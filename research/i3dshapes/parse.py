"""Entity payload parsers for .i3d.shapes version 10 (FS25).

Every entity payload starts with an I3DPart header:
    int32 nameLen, char[nameLen] name, pad to 4, uint32 id
Entity types seen: 1 shape, 2 spline (cubic), 3 navmesh, 4/5 tree shapes, 6 spline (linear)
"""
import struct
import numpy as np

OPT_NORMALS, OPT_UV1, OPT_UV2, OPT_UV3, OPT_UV4 = 0x1, 0x2, 0x4, 0x8, 0x10
OPT_COLOR, OPT_SKIN, OPT_TANGENTS, OPT_SINGLE_BLEND, OPT_GENERIC = 0x20, 0x40, 0x80, 0x100, 0x200
OPT_KNOWN = 0x3FF


class R:
    def __init__(self, data: bytes):
        self.d = data
        self.p = 0

    def bytes(self, n):
        if self.p + n > len(self.d):
            raise EOFError(f"need {n} at {self.p}, have {len(self.d) - self.p}")
        b = self.d[self.p:self.p + n]
        self.p += n
        return b

    def u8(self): return self.bytes(1)[0]
    def u16(self): return struct.unpack("<H", self.bytes(2))[0]
    def i32(self): return struct.unpack("<i", self.bytes(4))[0]
    def u32(self): return struct.unpack("<I", self.bytes(4))[0]
    def f32(self): return struct.unpack("<f", self.bytes(4))[0]

    def arr(self, dtype, count, cols=1):
        dt = np.dtype(dtype)
        a = np.frombuffer(self.bytes(dt.itemsize * count * cols), dtype=dt)
        return a.reshape(count, cols) if cols > 1 else a

    def align(self, n=4):
        self.p = (self.p + n - 1) // n * n

    @property
    def left(self): return len(self.d) - self.p


def part_header(r):
    n = r.i32()
    name = r.bytes(n).decode("latin-1")
    r.align(4)
    return name, r.u32()


def parse_shape(data: bytes, etype: int, version: int = 10) -> dict:
    r = R(data)
    s = {"kind": "shape", "etype": etype}
    s["name"], s["id"] = part_header(r)
    s["bv"] = None if etype == 5 else (r.f32(), r.f32(), r.f32(), r.f32())
    corners, nsub, nvert, opts = r.u32(), r.u32(), r.u32(), r.u32()
    s.update(corners=corners, nsub=nsub, nvert=nvert, opts=opts)
    s["vtxCompression"] = r.f32() if version >= 9 else None
    subs = []
    for _ in range(nsub):
        sub = {"firstVertex": r.u32(), "numVertices": r.u32(), "firstIndex": r.u32(), "numIndices": r.u32()}
        sub["uvDensity"] = [r.f32() for b in (OPT_UV1, OPT_UV2, OPT_UV3, OPT_UV4) if opts & b] if version >= 6 else []
        subs.append(sub)
    s["subsets"] = subs
    names = []
    for _ in range(nsub if version >= 9 else 0):
        n = r.u16()
        names.append(r.bytes(n).decode("latin-1"))
        r.align(2)
    r.align(4)
    s["materialSlots"] = names
    big = nvert > 0x10000
    s["indices"] = r.arr("<u4" if big else "<u2", corners)
    r.align(4)
    s["pos"] = r.arr("<f4", nvert, 3)
    if opts & OPT_NORMALS: s["normals"] = r.arr("<f4", nvert, 3)
    if opts & OPT_TANGENTS: s["tangents"] = r.arr("<f4", nvert, 4)
    for i, b in enumerate((OPT_UV1, OPT_UV2, OPT_UV3, OPT_UV4)):
        if opts & b: s[f"uv{i}"] = r.arr("<f4", nvert, 2)
    if opts & OPT_COLOR: s["color"] = r.arr("<f4", nvert, 4)
    if opts & OPT_SKIN:
        if opts & OPT_SINGLE_BLEND:
            s["blendIdx"] = r.arr("u1", nvert)
        else:
            s["blendW"] = r.arr("<f4", nvert, 4)
            s["blendIdx"] = r.arr("u1", nvert, 4)
    if opts & OPT_GENERIC: s["generic"] = r.arr("<f4", nvert)
    s["attach_offset"] = r.p
    atts = []
    if etype in (4, 5):
        # tree shapes: trailing tree/branch data instead of attachments - kept raw (layout open)
        s["attachments"] = None
        s["tail"] = r.d[r.p:]
        return s
    if r.left >= 4:
        na = r.u32()
        for _ in range(na):
            flags = r.u32()
            fl = (r.f32(), r.f32(), r.f32()) if flags & 4 else None
            n = r.i32()
            atts.append({"flags": flags, "floats": fl, "data": r.bytes(n)})
    s["attachments"] = atts
    s["tail"] = r.d[r.p:]
    return s


def parse_spline(data: bytes, etype: int, version: int = 10) -> dict:
    r = R(data)
    s = {"kind": "spline", "etype": etype}
    s["name"], s["id"] = part_header(r)
    s["flags1"] = r.u32()
    n = r.u32()
    s["points"] = r.arr("<f4", n, 3)
    s["flags2"] = r.u32() if version >= 10 else None
    s["tail"] = r.d[r.p:]
    return s


def parse_navmesh(data: bytes, etype: int, version: int = 10) -> dict:
    """Recast-like polygon navmesh (type 3), identical in v7/v9/v10."""
    r = R(data)
    s = {"kind": "navmesh", "etype": etype}
    s["name"], s["id"] = part_header(r)
    s["cellSize"], s["cellHeight"] = r.f32(), r.f32()
    s["bbMin"] = (r.f32(), r.f32(), r.f32())
    s["bbMax"] = (r.f32(), r.f32(), r.f32())
    nv, npoly, s["numPolyVerts"] = r.u32(), r.u32(), r.u32()
    s["verts"] = r.arr("<f4", nv, 3)
    polys = []
    for _ in range(npoly):
        n = r.u32()
        polys.append((r.arr("<u2", n), r.arr("<u2", n)))  # vertex indices, neighbour poly per edge (0xFFFF = border)
    s["polys"] = polys
    s["tail"] = r.d[r.p:]
    return s


def parse_raw_header(data: bytes, etype: int, version: int = 10) -> dict:
    r = R(data)
    s = {"kind": f"type{etype}", "etype": etype}
    s["name"], s["id"] = part_header(r)
    s["tail"] = r.d[r.p:]
    return s


def parse(entity, version=10):
    t = entity.type
    if t in (1, 4, 5):
        return parse_shape(entity.data, t, version)
    if t in (2, 6):
        return parse_spline(entity.data, t, version)
    if t == 3:
        return parse_navmesh(entity.data, t, version)
    return parse_raw_header(entity.data, t, version)
