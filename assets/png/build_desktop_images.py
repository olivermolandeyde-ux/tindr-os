#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Builds three deterministic 64x40 RGBA PNG scenes for the desktop image viewer.

Uses only the Python standard library (struct + zlib). Each scene has real
pixel content with sky, water/ground and silhouettes, stored with a varying PNG
row filter so the runtime decoder handles real compressed data.
"""
import struct
import zlib

W = 64
H = 40


def clamp(v):
    return 0 if v < 0 else 255 if v > 255 else int(v)


def fjord(x, y):
    # Blue sky, dark mountains and a pale blue fjord with a boat.
    if y < 16:
        t = y * 8
        return (90 + t, 150 + t // 2, 220, 255)
    if y < 21:
        ridge = 16 + ((x * 7 + y * 3) % 5)
        return (36, 52, 80, 255) if y <= ridge else (70, 92, 120, 255)
    if x in range(28, 38) and y in range(25, 29):
        return (230, 230, 225, 255) if y < 27 else (140, 60, 40, 255)
    if (x + y * 2) % 9 == 0 and y > 23:
        return (220, 240, 255, 255)
    return clamp(60 + (y - 21) * 4), clamp(110 + (y - 21) * 5), 190, 255


def fjell(x, y):
    # Warm sunset sky over two layered mountain ridges and a lake edge.
    if y < 14:
        return 240, clamp(120 + y * 8), 70 + y * 3, 255
    if y < 25:
        peak1 = 14 + abs(x - 22) // 2
        peak2 = 17 + abs(x - 47) // 2
        ridge = min(peak1, peak2)
        return (72, 58, 78, 255) if y >= ridge else (196, 112, 82, 255)
    if y < 34:
        return (56, 78, 110, 255)
    return (32, 48, 62, 255)


def skog(x, y):
    # Green forest: layered clouds, pine silhouettes and a grass floor.
    if y < 10:
        return (170, 205, 225, 255)
    if 4 <= y < 8 and (x // 8 + y // 4) % 2 == 0:
        return (235, 240, 240, 255)
    if y < 35:
        tree = (x * 5 + 3) % 11
        if tree < 3 or (y > 14 and (x * 3) % 7 < 2):
            return (22, 64, 40, 255)
        return clamp(48 + y), clamp(110 + (x % 17)), 58, 255
    return 70, clamp(128 + (x + y) % 12), 64, 255


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def chunk(out, kind, payload):
    out.extend(struct.pack(">I", len(payload)) + kind + payload)
    out.extend(struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF))


def write_png(name, fn):
    rows = [b"".join(bytes(fn(x, y)) for x in range(W)) for y in range(H)]
    bpp = 4
    raw = bytearray()
    prev = bytes(W * bpp)
    for y, row in enumerate(rows):
        ft = y % 5
        out = bytearray(row)
        for i in range(len(row)):
            a = row[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if ft == 1:
                out[i] = (row[i] - a) & 0xFF
            elif ft == 2:
                out[i] = (row[i] - b) & 0xFF
            elif ft == 3:
                out[i] = (row[i] - ((a + b) >> 1)) & 0xFF
            elif ft == 4:
                out[i] = (row[i] - paeth(a, b, c)) & 0xFF
        raw.append(ft)
        raw += out
        prev = row
    ihdr = struct.pack(">IIBBBBB", W, H, 8, 6, 0, 0, 0)
    png = bytearray(b"\x89PNG\r\n\x1a\n")
    chunk(png, b"IHDR", ihdr)
    chunk(png, b"IDAT", zlib.compress(bytes(raw), 9))
    chunk(png, b"IEND", b"")
    with open(name, "wb") as f:
        f.write(png)
    print("wrote", name, len(png), "bytes")


def main():
    write_png("zelqa-fjord.png", fjord)
    write_png("zelqa-fjell.png", fjell)
    write_png("zelqa-skog.png", skog)


if __name__ == "__main__":
    main()
