"""GDM density maps (FS25). Spec basis: Paint-a-Farm/grleconvert docs/GDM_FORMAT.md, re-verified here.

Map is split into chunks (32x32); the channels are split into 'compression ranges' (channel boundaries).
For every chunk, for every range one block:
    u8 bitDepth · u8 paletteCount · u16 palette[paletteCount] · bitmap (chunk^2 * bitDepth / 8 bytes, LSB first)
bitDepth 0 = uniform (palette[0]); with palette: bitmap holds palette indices; else raw values.
"""
import struct
import numpy as np


def parse_header(d: bytes):
    if d[:4] == b'"MDF':
        version = struct.unpack_from("<I", d, 4)[0]
        dimL, chunkL, b10, nch, nrng, tic = d[8:14]
        extra = d[14:16]
        p = 16
    elif d[:4] == b"!MDF":
        version = None
        dimL, chunkL, b10, nch, nrng = d[4:9]
        tic, extra = None, b""
        p = 9
    else:
        raise ValueError(d[:4])
    bounds = list(d[p:p + nrng - 1]); p += nrng - 1
    return dict(magic=d[:4], version=version, dimLog2=dimL, chunkLog2=chunkL, byte10=b10, channels=nch,
                ranges=nrng, typeIndexChannels=tic, extra=extra, bounds=bounds, dataStart=p)


def header_bytes(h) -> bytes:
    if h["magic"] == b'"MDF':
        b = b'"MDF' + struct.pack("<I", h["version"]) + bytes([h["dimLog2"], h["chunkLog2"], h["byte10"], h["channels"],
                                                             h["ranges"], h["typeIndexChannels"]]) + h["extra"]
    else:
        b = b"!MDF" + bytes([h["dimLog2"], h["chunkLog2"], h["byte10"], h["channels"], h["ranges"]])
    return b + bytes(h["bounds"])


def decode(d: bytes):
    """Returns header, and per range an array [nChunks, chunk*chunk] of uint16 values (chunk-major)."""
    h = parse_header(d)
    dim = 1 << (h["dimLog2"] + 5); cs = 1 << h["chunkLog2"]; npx = cs * cs
    nchunks = (dim // cs) ** 2
    planes = [np.zeros((nchunks, npx), np.uint16) for _ in range(h["ranges"])]
    blocks = [[None] * nchunks for _ in range(h["ranges"])]
    p = h["dataStart"]
    for c in range(nchunks):
        for r in range(h["ranges"]):
            bd, pc = d[p], d[p + 1]
            pal = np.frombuffer(d, "<u2", pc, p + 2) if pc else np.zeros(0, np.uint16)
            p += 2 + 2 * pc
            if bd == 0:
                planes[r][c] = pal[0] if pc else 0
            else:
                nb = npx * bd // 8
                bits = np.unpackbits(np.frombuffer(d, np.uint8, nb, p), bitorder="little").reshape(npx, bd)
                idx = (bits.astype(np.uint16) << np.arange(bd, dtype=np.uint16)).sum(1).astype(np.uint16)
                planes[r][c] = pal[idx] if pc else idx
                p += nb
            blocks[r][c] = (bd, pc)
    h["dim"], h["chunk"], h["consumed"] = dim, cs, p
    return h, planes, blocks


def encode_block(vals: np.ndarray, width: int, max_pal_bits: int = 2) -> bytes:
    """width = number of channels (bits) in this compression range; max_pal_bits = header byte10."""
    u = np.unique(vals)
    if len(u) == 1:
        return bytes([0, 1]) + struct.pack("<H", int(u[0]))
    if len(u) <= (1 << max_pal_bits):
        bd = max(1, (len(u) - 1).bit_length())
        # palette order = order of first appearance (row-major pixel scan)
        _, first = np.unique(vals, return_index=True)
        pal = vals[np.sort(first)]
        lut = {int(v): i for i, v in enumerate(pal)}
        idx = np.vectorize(lut.__getitem__, otypes=[np.uint32])(vals)
        head = bytes([bd, len(pal)]) + pal.astype("<u2").tobytes()
    else:
        bd = width
        idx = vals
        head = bytes([bd, 0])
    bits = ((idx[:, None].astype(np.uint32) >> np.arange(bd)) & 1).astype(np.uint8)
    return head + np.packbits(bits.reshape(-1), bitorder="little").tobytes()


def range_widths(h):
    b = [0] + h["bounds"] + [h["channels"]]
    return [b[i + 1] - b[i] for i in range(h["ranges"])]


def to_image(h, planes) -> np.ndarray:
    """Combine ranges and un-chunk -> [dim, dim] uint32 full values."""
    dim, cs = h["dim"], h["chunk"]; n = dim // cs
    full = np.zeros(planes[0].shape, np.uint32); shift = 0
    for p, w in zip(planes, range_widths(h)):
        full |= p.astype(np.uint32) << shift; shift += w
    return full.reshape(n, n, cs, cs).transpose(0, 2, 1, 3).reshape(dim, dim)


def from_image(h, img) -> list:
    dim, cs = h["dim"], h["chunk"]; n = dim // cs
    full = np.asarray(img, np.uint32).reshape(n, cs, n, cs).transpose(0, 2, 1, 3).reshape(n * n, cs * cs)
    planes = []; shift = 0
    for w in range_widths(h):
        planes.append(((full >> shift) & ((1 << w) - 1)).astype(np.uint16)); shift += w
    return planes


def encode(h, planes) -> bytes:
    out = [header_bytes(h)]
    ws = range_widths(h)
    for c in range(planes[0].shape[0]):
        for r in range(len(planes)):
            out.append(encode_block(planes[r][c], ws[r], h["byte10"]))
    return b"".join(out)
