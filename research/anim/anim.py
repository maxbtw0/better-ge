"""Leser/Schreiber für `.i3d.anim` (FS25, Version 7-10). Beschreibung: docs/format/i3d-anim.md.

Datei:  u32 version, u32 n, Set[n]           Set:   str name, u32 n, Clip[n]
Clip:   str name, f32 dauer, u32 n, Spur[n]  Spur:  u32 nodeId, u32 n, Key[n]
Key:    f32 zeit, u32 maske, je gesetztem Bit 0/1/2 drei f32 (Translation, Rotation, Skalierung)
str:    u32 laenge, Bytes, mit Nullen auf 4 Byte aufgefuellt
"""
import struct
from dataclasses import dataclass, field

import numpy as np

T, R, S = 1, 2, 4
KNOWN = 0b11_1111_0111  # Bit 3 (vermutlich Sichtbarkeit) kam nie vor, seine Daten sind unbekannt


@dataclass
class Track:
    node_id: int
    time: np.ndarray  # (n,) f32, ms
    mask: np.ndarray  # (n,) u32
    values: np.ndarray  # (n, 3 * Kanaele) f32, Rotation in Radiant

    def channel(self, bit):
        """(n, 3) Werte eines Kanals oder None."""
        m = int(self.mask[0]) if len(self.mask) else 0
        if not m & bit:
            return None
        o = 3 * (m & (bit - 1)).bit_count()
        return self.values[:, o:o + 3]


@dataclass
class Clip:
    name: bytes
    duration: float
    tracks: list = field(default_factory=list)


@dataclass
class Set:
    name: bytes
    clips: list = field(default_factory=list)


@dataclass
class Anim:
    version: int
    sets: list


def parse(d: bytes) -> Anim:
    p = 0

    def u32():
        nonlocal p
        v, = struct.unpack_from("<I", d, p)
        p += 4
        return v

    def text():
        nonlocal p
        n = u32()
        s, pad = d[p:p + n], d[p + n:p + n + (-n % 4)]
        if len(s) != n or any(pad):
            raise ValueError(f"Text bei {p:#x}")
        p += n + (-n % 4)
        return s

    def track():
        nonlocal p
        node, n = u32(), u32()
        if n == 0:
            return Track(node, np.zeros(0, "<f4"), np.zeros(0, "<u4"), np.zeros((0, 0), "<f4"))
        mask, = struct.unpack_from("<I", d, p + 4)
        if mask & ~KNOWN:
            raise ValueError(f"Maske {mask:#x} bei {p:#x}")
        width = 3 * (mask & 7).bit_count()
        k = np.frombuffer(d, np.dtype([("t", "<f4"), ("m", "<u4"), ("v", "<f4", (width,))]), n, p)
        p += k.nbytes
        if ((k["m"] & 7) != (mask & 7)).any() or (k["m"] & ~np.uint32(KNOWN)).any():
            raise ValueError(f"Kanaele wechseln in der Spur von Node {node}")
        return Track(node, k["t"].copy(), k["m"].copy(), k["v"].copy())

    def clip():
        nonlocal p
        name = text()
        duration = np.frombuffer(d, "<f4", 1, p)[0]
        p += 4
        return Clip(name, duration, [track() for _ in range(u32())])

    version = u32()
    if not 7 <= version <= 10:
        raise ValueError(f"Version {version}")
    a = Anim(version, [])
    for _ in range(u32()):
        name = text()
        a.sets.append(Set(name, [clip() for _ in range(u32())]))
    if p != len(d):
        raise ValueError(f"{len(d) - p} Restbytes")
    return a


def write(a: Anim) -> bytes:
    out = bytearray()

    def u32(v):
        out.extend(struct.pack("<I", v))

    def text(s):
        u32(len(s))
        out.extend(s + bytes(-len(s) % 4))

    u32(a.version)
    u32(len(a.sets))
    for s in a.sets:
        text(s.name)
        u32(len(s.clips))
        for c in s.clips:
            text(c.name)
            out.extend(np.float32(c.duration).tobytes())
            u32(len(c.tracks))
            for t in c.tracks:
                u32(t.node_id)
                u32(len(t.time))
                k = np.zeros(len(t.time), np.dtype([("t", "<f4"), ("m", "<u4"), ("v", "<f4", (t.values.shape[1],))]))
                k["t"], k["m"], k["v"] = t.time, t.mask, t.values
                out.extend(k.tobytes())
    return bytes(out)
