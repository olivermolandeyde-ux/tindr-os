#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Builds the first-party 64x64 RGBA PNG demo drawn by the gfx showcase.

Uses only the Python standard library (struct + zlib). The image is a simple
ribbon-orb inspired badge: a blue-to-teal field, diagonal ribbon bands, and a
transparent rounded corner, so the decoder is exercised with all four channels
and a PNG row filter chosen per row.
"""
import struct
import zlib

W = H = 64


def pixel(x, y):
    # Rounded-square mask with radius 12 (integer distance check).
    cx = min(max(x, 12), W - 1 - 12)
    cy = min(max(y, 12), H - 1 - 12)
    dx, dy = x - cx, y - cy
    if dx * dx + dy * dy > 12 * 12:
        return (0, 0, 0, 0)
    # Diagonal ribbon bands.
    band = ((x + y * 2) * 3) % 64
    if (x + y) % 16 < 2:
        return (235, 245, 255, 255)
    if band < 12:
        return (32, 110, 210, 255)
    if band < 32:
        return (20, 150, 180, 255)
    return (14, 42, 72, 255)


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


def main():
    rows = [b"".join(bytes(pixel(x, y)) for x in range(W)) for y in range(H)]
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
    with open("zelqa-demo.png", "wb") as f:
        f.write(png)
    print("wrote zelqa-demo.png", len(png), "bytes")


if __name__ == "__main__":
    main()
