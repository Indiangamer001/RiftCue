"""Generate assets/riftcue.ico (PNG-compressed ICO entries) with no dependencies.

Run: python assets/make_icon.py
"""
from __future__ import annotations

import math
import struct
import zlib
from pathlib import Path

SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
SS = 4  # supersampling factor


def clamp(v: float, lo: float = 0.0, hi: float = 1.0) -> float:
    return lo if v < lo else hi if v > hi else v


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def round_rect(x: float, y: float, x0: float, y0: float, x1: float, y1: float, r: float) -> bool:
    if x < x0 or x > x1 or y < y0 or y > y1:
        return False
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def sample(x,y):
    if not round_rect(x,y,0,0,1,1,.225):
        return 0,0,0,0
    x*=100
    y*=100
    ink=(.035,.078,.125,1)
    mint=(.43-.21*y/100,1-.13*y/100,.74+.16*y/100,1)
    # Open bowl over a diagonal rift. The lower stroke points downrange.
    outer=(19<=x<=57 and 17<=y<=59) or (x-57)**2+(y-38)**2<=441
    inner=(x<=57 and 31<=y<=45) or (x-57)**2+(y-38)**2<=49
    if outer and not inner and x+.86*y>=34:return ink
    if 19<=x<=35 and 28<=y<=83 and (y<=45 or x+.86*y<=90):return ink
    if 65<=y<=83 and 42+.83*(y-65)<=x<=63+.83*(y-65):return ink
    return mint


def render(size: int) -> bytes:
    """Render RGBA bytes for one square icon size."""
    out = bytearray()
    n = size * SS
    inv = 1.0 / n
    for py in range(size):
        for px in range(size):
            ar = ag = ab = aa = 0.0
            for sy in range(SS):
                y = (py * SS + sy + 0.5) * inv
                for sx in range(SS):
                    x = (px * SS + sx + 0.5) * inv
                    r, g, b, a = sample(x, y)
                    ar += r * a
                    ag += g * a
                    ab += b * a
                    aa += a
            cnt = SS * SS
            a = aa / cnt
            if a > 1e-9:
                r, g, b = ar / aa, ag / aa, ab / aa
            else:
                r = g = b = 0.0
            out += bytes((
                int(clamp(r) * 255 + 0.5),
                int(clamp(g) * 255 + 0.5),
                int(clamp(b) * 255 + 0.5),
                int(clamp(a) * 255 + 0.5),
            ))
    return bytes(out)


def png_encode(size: int, rgba: bytes) -> bytes:
    raw = bytearray()
    stride = size * 4
    for y in range(size):
        raw.append(0)  # filter: none
        raw += rgba[y * stride:(y + 1) * stride]

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def main() -> None:
    images = []
    for s in SIZES:
        png = png_encode(s, render(s))
        images.append((s, png))
        if s==256: Path(__file__).with_name("RiftCue.png").write_bytes(png)
        print(f"rendered {s}x{s}: {len(png)} bytes")
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = bytearray()
    blob = bytearray()
    for s, png in images:
        dim = 0 if s >= 256 else s
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset + len(blob))
        blob += png
    out = Path(__file__).resolve().parent / "riftcue.ico"
    out.write_bytes(header + entries + blob)
    print(f"wrote {out} ({out.stat().st_size} bytes)")


if __name__ == "__main__":
    main()

def panel_logos():
    import re
    global sample
    original = sample
    skins = re.findall(r'skin\("[^"]+",0x\w+,0x\w+,0x(\w+),0x(\w+)\)',(Path(__file__).parent.parent/'src/themes.rs').read_text())
    for i,(a,b) in enumerate(skins):
        stops=[a,b] if i!=6 else ['bf842a','ffe599','fff7bf','b77b2e','ffe595']
        def gradient(x,y):
            rgb=original(x,y)
            if not rgb[3] or rgb[0]<0.1:return rgb
            f=(0.41*x+0.59*y)*(len(stops)-1)
            j=int(f)
            return tuple(lerp(int(stops[j][n:n+2],16),int(stops[j+1][n:n+2],16),f-j)/255 for n in (0,2,4))+(1.,)
        sample=gradient
        png=png_encode(96,render(96))
        Path(__file__).with_name('skin%d.ico'%i).write_bytes(struct.pack('<HHHBBBBHHII',0,1,1,96,96,0,0,1,32,len(png),22)+png)
    sample=original
if __name__=='__main__':panel_logos()
