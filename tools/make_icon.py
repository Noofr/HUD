"""Draw the program's icon in every size into crates/hud-app/icons (stdlib only).

One of the crew looks over the edge of a dark tile. Its two eyes and the visor between them are an H. ui/logo.svg is the
same head without the tile. All lengths are on a tile of 128 by 128.
"""
import pathlib, struct, zlib
from math import hypot

TILE, HEAD = (0x0D, 0x0F, 0x13), (0x5F, 0xC4, 0xB3)
OUT = pathlib.Path(__file__).resolve().parent.parent / "crates/hud-app/icons"
PNGS = {"32x32": 32, "64x64": 64, "128x128": 128, "128x128@2x": 256, "icon": 512, "StoreLogo": 50,
        **{f"Square{n}x{n}Logo": n for n in (30, 44, 71, 89, 107, 142, 150, 284, 310)}}


def box(x, y, x0, y0, x1, y1, r):
    """How far (x, y) is outside a box with round corners; inside it is negative."""
    qx, qy = abs(x - (x0 + x1) / 2) - (x1 - x0) / 2 + r, abs(y - (y0 + y1) / 2) - (y1 - y0) / 2 + r
    return hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - r


def png(n, margin=0.0):
    scale = 128 / (n * (1 - 2 * margin))
    cover = lambda d: min(1.0, max(0.0, 0.5 - d / scale))
    raw = bytearray()
    for j in range(n):
        raw.append(0)
        y = (j + 0.5 - n * margin) * scale
        for i in range(n):
            x = (i + 0.5 - n * margin) * scale
            head = min(hypot(x - 64, y - 80) - 50, box(x, y, 14, 80, 114, 200, 0))
            visor = min(box(x, y, 46, 58, 60, 94, 7), box(x, y, 86, 58, 100, 94, 7), box(x, y, 53, 72.5, 93, 79.5, 0))
            k = cover(head) * (1 - cover(visor))
            raw += bytes(round(a + (b - a) * k) for a, b in zip(TILE, HEAD))
            raw.append(round(255 * cover(box(x, y, 0, 0, 128, 128, 29))))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")


for name, n in PNGS.items():
    (OUT / f"{name}.png").write_bytes(png(n))

sizes = [32, 16, 24, 48, 64, 256]
images, at, entries = [png(n) for n in sizes], 6 + 16 * len(sizes), b""
for n, d in zip(sizes, images):
    entries += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(d), at)
    at += len(d)
(OUT / "icon.ico").write_bytes(struct.pack("<HHH", 0, 1, len(sizes)) + entries + b"".join(images))

# a Mac leaves a tenth of the picture free on each side; it cannot read a PNG in its two smallest kinds, and does without
mac = {n: png(n, 100 / 1024) for n in (32, 64, 128, 256, 512, 1024)}
kinds = [("ic11", 32), ("ic12", 64), ("ic07", 128), ("ic13", 256), ("ic08", 256), ("ic14", 512), ("ic09", 512), ("ic10", 1024)]
body = b"".join(k.encode() + struct.pack(">I", 8 + len(mac[n])) + mac[n] for k, n in kinds)
(OUT / "icon.icns").write_bytes(b"icns" + struct.pack(">I", 8 + len(body)) + body)
