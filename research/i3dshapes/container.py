"""Container layer of .i3d.shapes: header + encrypted entity list.

Layout (version >= 4, little endian):
    byte version, byte 0, byte seed, byte 0          (plain)
    [call] int32 entityCount                          (encrypted, own cipher call)
    per entity:
        [call] int32 type
        [call] int32 size
        [call] byte[size] data
"""
import struct
from dataclasses import dataclass, field
from .cipher import CipherCursor


@dataclass
class Entity:
    type: int
    data: bytes


@dataclass
class ShapesFile:
    version: int
    seed: int
    entities: list = field(default_factory=list)


def read_header(raw: bytes):
    b1, b2, b3, b4 = raw[:4]
    if b1 >= 4:
        return b1, b3
    if b4 in (2, 3):
        return b4, b2
    raise ValueError(f"unknown header {raw[:4].hex()}")


def load(path: str) -> ShapesFile:
    with open(path, "rb") as f:
        return loads(f.read())


def loads(raw: bytes) -> ShapesFile:
    version, seed = read_header(raw)
    if version < 4:
        raise NotImplementedError("big-endian versions 2/3 not supported")
    cur = CipherCursor(seed)
    pos = 4

    def rd(n):
        nonlocal pos
        out = cur.process(raw[pos:pos + n])
        pos += n
        return out

    count = struct.unpack("<i", rd(4))[0]
    if not 0 <= count <= 10_000_000:
        raise ValueError(f"bad entity count {count} - wrong seed?")
    ents = []
    for _ in range(count):
        t = struct.unpack("<i", rd(4))[0]
        sz = struct.unpack("<i", rd(4))[0]
        if sz < 0 or pos + sz > len(raw):
            raise ValueError(f"bad entity size {sz} at {pos}")
        ents.append(Entity(t, rd(sz)))
    if pos != len(raw):
        raise ValueError(f"trailing bytes: {len(raw) - pos}")
    return ShapesFile(version, seed, ents)


class _Plain:
    def process(self, data):
        return bytes(data)


def dumps(sf: ShapesFile, plain: bool = False) -> bytes:
    """plain=True: write payload unencrypted (experiment: does GE treat seed 0 as 'no cipher'?)"""
    cur = _Plain() if plain else CipherCursor(sf.seed)
    out = [bytes([sf.version, 0, sf.seed, 0])]
    out.append(cur.process(struct.pack("<i", len(sf.entities))))
    for e in sf.entities:
        out.append(cur.process(struct.pack("<i", e.type)))
        out.append(cur.process(struct.pack("<i", len(e.data))))
        out.append(cur.process(e.data))
    return b"".join(out)


def save(sf: ShapesFile, path: str, plain: bool = False):
    open(path, "wb").write(dumps(sf, plain))
