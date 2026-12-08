"""Stream cipher of .i3d.shapes (Salsa20-like, 10 double rounds, 64-byte blocks).

The keystream position is a 64-bit *block* counter. IMPORTANT quirk: every
read/write call starts at the current block counter and advances it by
ceil(len/64) blocks, i.e. a 4-byte int32 consumes a whole 64-byte block of
keystream. So the cipher layout depends on the sequence of I/O calls.
"""
import numpy as np
from .cipher_keys import KEY_CONST

_KEYS = np.array(KEY_CONST, dtype=np.uint32).reshape(256, 16)


def _rol(x, b):
    return (x << np.uint32(b)) | (x >> np.uint32(32 - b))


def keystream(seed: int, first_block: int, n_blocks: int) -> np.ndarray:
    """Return n_blocks*16 uint32 keystream words starting at block first_block."""
    key = _KEYS[seed].copy()
    km = np.tile(key, (n_blocks, 1))
    ctr = np.uint64(first_block) + np.arange(n_blocks, dtype=np.uint64)
    km[:, 8] = (ctr & np.uint64(0xFFFFFFFF)).astype(np.uint32)
    km[:, 9] = (ctr >> np.uint64(32)).astype(np.uint32)
    t = km.copy()

    def s1(a, b, c, d):
        t[:, c] ^= _rol(t[:, b] + t[:, a], 7)
        t[:, d] ^= _rol(t[:, c] + t[:, a], 9)
        t[:, b] ^= _rol(t[:, c] + t[:, d], 13)
        t[:, a] ^= _rol(t[:, b] + t[:, d], 18)  # ror 14 == rol 18

    def s2(a, b, c, d):
        t[:, c] ^= _rol(t[:, b] + t[:, a], 7)
        t[:, d] ^= _rol(t[:, b] + t[:, c], 9)
        t[:, a] ^= _rol(t[:, c] + t[:, d], 13)
        t[:, b] ^= _rol(t[:, d] + t[:, a], 18)

    with np.errstate(over="ignore"):
        for _ in range(10):
            s1(0x0, 0xC, 0x4, 0x8)
            s1(0x5, 0x1, 0x9, 0xD)
            s1(0xA, 0x6, 0xE, 0x2)
            s1(0xF, 0xB, 0x3, 0x7)
            s2(0x3, 0x0, 0x1, 0x2)
            s2(0x4, 0x5, 0x6, 0x7)
            s1(0xA, 0x9, 0xB, 0x8)
            s2(0xE, 0xF, 0xC, 0xD)
        return (km + t).reshape(-1)


class CipherCursor:
    """Applies the cipher call-by-call, tracking the block counter."""

    def __init__(self, seed: int):
        self.seed = seed
        self.block = 0

    def process(self, data: bytes) -> bytes:
        n = len(data)
        if n == 0:
            return b""
        nb = (n + 63) // 64
        ks = keystream(self.seed, self.block, nb).view(np.uint8)[:n]  # LE host
        self.block += nb
        return (np.frombuffer(data, dtype=np.uint8) ^ ks).tobytes()
