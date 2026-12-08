"""GRLE info layers (FS25). Spec basis: Paint-a-Farm/grleconvert docs/GRLE_FORMAT.md.

Header (21 bytes): "GRLE", u16 version=1, u16 width/256, u16 0, u16 height/256, u8 0, u8 channels, u8[3] 0,
u32 payloadSize (at offset 17). Payload = RLE stream from offset 21 (the community docs read this as a 20-byte header + skip byte).
RLE: a value that repeats is written twice followed by (runLength-2) as 0xFF-extended count;
a single value is written once.
"""
import struct
import numpy as np


def decode(data: bytes):
    assert data[:4] == b"GRLE", data[:4]
    ver, w, _, h, _, ch = struct.unpack_from("<HHHHBB", data, 4)
    assert data[14:17] == b"\0\0\0", data[14:17]
    size = struct.unpack_from("<I", data, 17)[0]
    W, H = w * 256, h * 256
    n = W * H * ch
    out = bytearray(n)
    o = 0
    i = 21
    end = 21 + size
    d = data
    while i + 1 < end and o < n:
        a, b = d[i], d[i + 1]
        if a == b:
            i += 2
            c = 0
            while d[i] == 0xFF:
                c += 255; i += 1
            c += d[i] + 2; i += 1
            out[o:o + c] = bytes([a]) * c
            o += c
        else:
            out[o] = a; o += 1; i += 1
    if i == end - 1 and o < n:      # trailing single value
        out[o] = d[i]; o += 1; i += 1
    hdr = dict(version=ver, width=W, height=H, channels=ch, consumed=i - 21, size=size, decoded=o)
    return np.frombuffer(bytes(out), np.uint8).reshape(H, W) if ch == 1 else np.frombuffer(bytes(out), np.uint8), hdr


def encode(img: np.ndarray, version=1, channels=1) -> bytes:
    flat = np.ascontiguousarray(img, np.uint8).reshape(-1)
    # run boundaries
    change = np.flatnonzero(np.diff(flat)) + 1
    starts = np.concatenate(([0], change)); ends = np.concatenate((change, [len(flat)]))
    body = bytearray()
    for s, e in zip(starts.tolist(), ends.tolist()):
        v = int(flat[s]); L = e - s
        if L == 1:
            body.append(v)
        else:
            body += bytes((v, v))
            c = L - 2
            while c >= 255:
                body.append(0xFF); c -= 255
            body.append(c)
    H, W = img.shape[:2]
    hdr = b"GRLE" + struct.pack("<HHHHBB3sI", version, W // 256, 0, H // 256, 0, channels, b"\0\0\0", len(body))
    return hdr + bytes(body)
