#!/usr/bin/env python3
"""Generates the Linux tray icons from the macOS template icon (app/src-tauri/icons/tray@2x.png).

StatusNotifier / AppIndicator hosts show the pixmap as it is, on a panel that may be dark (GNOME)
or light (KDE Plasma light theme, Xfce, MATE…). The Linux icons draw the template glyph in white
over its silhouette filled in a dark colour (and widened by a thin outline): on a dark panel the
dark plate blends in and the icon looks like a white one, on a light panel it reads as a dark nib
with white strokes. A second variant adds a red dot, shown while listening:

    tray-linux@2x.png             idle
    tray-linux-listening@2x.png   listening

Standard library only, and deterministic: run it again after changing the template, from the
repository root:

    python3 scripts/tray-icons.py
"""
import math
import struct
import zlib
from collections import deque
from pathlib import Path

ICONS = Path(__file__).resolve().parent.parent / "app" / "src-tauri" / "icons"
GLYPH = (255, 255, 255)
OUTLINE = (0x1A, 0x1A, 0x1A)
OUTLINE_RADIUS = 1.25  # pixels at 2x, a little over half a pixel on the panel
LIVE = (0xDC, 0x3D, 0x43)  # the UI's --live colour
DOT_CENTER = (36.5, 36.5)
DOT_RADIUS = 5.5


def read_png(path):
    """Width, height and rows of (r, g, b, a) floats in 0..1 of an 8-bit RGBA PNG."""
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    pos, idat, width, height = 8, b"", 0, 0
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind, body = data[pos + 4 : pos + 8], data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, color, _, _, interlace = struct.unpack(">IIBBBBB", body)
            assert (depth, color, interlace) == (8, 6, 0), "8-bit RGBA, not interlaced"
        elif kind == b"IDAT":
            idat += body
    raw, stride, prev, rows = zlib.decompress(idat), width * 4, bytes(width * 4), []
    for y in range(height):
        line = raw[y * (stride + 1) : (y + 1) * (stride + 1)]
        kind, cur = line[0], bytearray(line[1:])
        for i in range(stride):
            a = cur[i - 4] if i >= 4 else 0
            b = prev[i]
            c = prev[i - 4] if i >= 4 else 0
            if kind == 1:
                cur[i] = (cur[i] + a) & 0xFF
            elif kind == 2:
                cur[i] = (cur[i] + b) & 0xFF
            elif kind == 3:
                cur[i] = (cur[i] + (a + b) // 2) & 0xFF
            elif kind == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                cur[i] = (cur[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 0xFF
        prev = bytes(cur)
        rows.append([tuple(v / 255 for v in cur[x * 4 : x * 4 + 4]) for x in range(width)])
    return width, height, rows


def write_png(path, rows):
    width, height = len(rows[0]), len(rows)
    raw = b"".join(
        b"\x00" + bytes(round(min(max(v, 0.0), 1.0) * 255) for px in row for v in px) for row in rows
    )

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def over(top, bottom):
    """`top` composited over `bottom`, straight (not premultiplied) RGBA."""
    ta, ba = top[3], bottom[3]
    a = ta + ba * (1 - ta)
    if a == 0:
        return (0.0, 0.0, 0.0, 0.0)
    return tuple((top[i] * ta + bottom[i] * ba * (1 - ta)) / a for i in range(3)) + (a,)


def disc(x, y, center, radius):
    """Anti-aliased coverage of pixel (x, y) by a disc."""
    d = math.hypot(x + 0.5 - center[0], y + 0.5 - center[1])
    return min(max(radius + 0.5 - d, 0.0), 1.0)


def rgb(color, alpha):
    return tuple(v / 255 for v in color) + (alpha,)


def silhouette(width, height, alpha):
    """Glyph coverage with every region it encloses filled (not reachable from the border)."""
    outside = [[False] * width for _ in range(height)]
    todo = deque([(x, y) for x in range(width) for y in (0, height - 1)])
    todo.extend((x, y) for y in range(height) for x in (0, width - 1))
    while todo:
        x, y = todo.popleft()
        if 0 <= x < width and 0 <= y < height and not outside[y][x] and alpha[y][x] < 0.5:
            outside[y][x] = True
            todo.extend([(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)])
    return [[alpha[y][x] if outside[y][x] else 1.0 for x in range(width)] for y in range(height)]


def outlined(width, height, alpha):
    """White glyph over its widened, filled silhouette in a dark colour."""
    plate = silhouette(width, height, alpha)
    reach = math.ceil(OUTLINE_RADIUS + 1)
    rows = []
    for y in range(height):
        row = []
        for x in range(width):
            halo = 0.0
            for dy in range(-reach, reach + 1):
                for dx in range(-reach, reach + 1):
                    sx, sy = x + dx, y + dy
                    if 0 <= sx < width and 0 <= sy < height and plate[sy][sx] > 0:
                        cover = min(max(OUTLINE_RADIUS + 0.5 - math.hypot(dx, dy), 0.0), 1.0)
                        halo = max(halo, plate[sy][sx] * cover)
            row.append(over(rgb(GLYPH, alpha[y][x]), rgb(OUTLINE, halo)))
        rows.append(row)
    return rows


def with_dot(rows):
    """Red dot with a dark ring, on top of the icon (bottom right corner)."""
    out = []
    for y, row in enumerate(rows):
        line = []
        for x, px in enumerate(row):
            px = over(rgb(OUTLINE, disc(x, y, DOT_CENTER, DOT_RADIUS + OUTLINE_RADIUS)), px)
            line.append(over(rgb(LIVE, disc(x, y, DOT_CENTER, DOT_RADIUS)), px))
        out.append(line)
    return out


def main():
    width, height, template = read_png(ICONS / "tray@2x.png")
    alpha = [[px[3] for px in row] for row in template]
    idle = outlined(width, height, alpha)
    write_png(ICONS / "tray-linux@2x.png", idle)
    write_png(ICONS / "tray-linux-listening@2x.png", with_dot(idle))


if __name__ == "__main__":
    main()
