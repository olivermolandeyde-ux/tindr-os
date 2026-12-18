#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Builds ZelqaTest.ttf: a small TrueType font of our own for M10 T2.

The font has line and quadratic-contour glyphs (with implied on-curve
midpoints), holes, and a scaled composite glyph, plus a cmap format 4 and a
cmap format 12 subtable. It stays small so the TrueType rasteriser and the
font cache can be tested with real glyf/loca/cmap data on the host and in QEMU.

Run from this directory: python3 build.py
"""
import struct
from pathlib import Path

OUT = Path(__file__).with_name("ZelqaTest.ttf")
UNITS = 1000


def area2(pts):
    return sum(pts[i][0] * pts[(i + 1) % len(pts)][1]
               - pts[(i + 1) % len(pts)][0] * pts[i][1] for i in range(len(pts)))


def poly(*pts):
    """An on-curve polygon, turned clockwise (TrueType outer direction)."""
    pts = [(int(x), int(y), True) for x, y in pts]
    if area2(pts) > 0:
        pts.reverse()
    return pts


def hole(*pts):
    """An on-curve polygon turned counter-clockwise, so it cuts a hole."""
    pts = [(int(x), int(y), True) for x, y in pts]
    if area2(pts) < 0:
        pts.reverse()
    return pts


def ellipse(cx, cy, rx, ry, clockwise=True):
    """A quadratic contour with implied on-curve midpoints between off-curve points."""
    # Two off-curve points per quadrant give an implied on-curve point at each
    # cardinal direction; top and bottom are explicit on-curve points.
    pts = [
        (cx, cy + ry, True),
        (cx + rx, cy + ry, False),
        (cx + rx, cy - ry, False),
        (cx, cy - ry, True),
        (cx - rx, cy - ry, False),
        (cx - rx, cy + ry, False),
    ]
    if not clockwise:
        pts = [pts[0]] + list(reversed(pts[1:]))
    return pts


# (name, codepoint or None, advance, contours) where a contour is a list of
# (x, y, on_curve) points, or a composite description dict.
GLYPHS = []


def glyph(name, cp, advance, contours):
    GLYPHS.append({"name": name, "cp": cp, "advance": advance, "contours": contours})
    return len(GLYPHS) - 1


# 0 .notdef: rectangle with a counter.
notdef = glyph(
    ".notdef", None, 600,
    [poly((80, 0), (520, 0), (520, 700), (80, 700)),
     hole((160, 80), (160, 620), (440, 620), (440, 80))],
)
# 1 space
glyph("space", 0x20, 250, [])
# 2 A
a_glyph = glyph(
    "A", 0x41, 620,
    [poly((40, 0), (240, 700), (360, 700), (580, 0), (470, 0), (405, 220), (210, 220), (145, 0)),
     hole((260, 260), (340, 260), (300, 480))],
)
# 3 E
glyph("E", 0x45, 560,
      [poly((100, 0), (500, 0), (500, 110), (210, 110), (210, 300), (450, 300),
            (450, 410), (210, 410), (210, 590), (500, 590), (500, 700), (100, 700))])
# 4 F
glyph("F", 0x46, 540,
      [poly((100, 0), (210, 0), (210, 300), (450, 300), (450, 410), (210, 410),
            (210, 590), (500, 590), (500, 700), (100, 700))])
# 5 H
glyph("H", 0x48, 640,
      [poly((80, 0), (190, 0), (190, 300), (450, 300), (450, 0), (560, 0),
            (560, 700), (450, 700), (450, 410), (190, 410), (190, 700), (80, 700))])
# 6 L
glyph("L", 0x4C, 520,
      [poly((100, 0), (500, 0), (500, 110), (210, 110), (210, 700), (100, 700))])
# 7 O: ellipse with implied on-curve points and a counter.
o_glyph = glyph(
    "O", 0x4F, 620,
    [ellipse(310, 350, 240, 360, True), ellipse(310, 350, 140, 250, False)],
)
# 8 Q: O plus a tail (overlapping same-direction contour).
glyph(
    "Q", 0x51, 640,
    [ellipse(310, 350, 240, 360, True), ellipse(310, 350, 140, 250, False),
     poly((410, 190), (520, 60), (590, 130), (480, 260))],
)
# 9 T
glyph("T", 0x54, 600,
      [poly((240, 0), (360, 0), (360, 590), (540, 590), (540, 700),
            (60, 700), (60, 590), (240, 590))])
# 10 Z
glyph("Z", 0x5A, 600,
      [poly((70, 0), (530, 0), (530, 110), (200, 590), (530, 590), (530, 700),
            (70, 700), (70, 590), (400, 110), (70, 110))])
# 11 o
o_small = glyph(
    "o", 0x6F, 520,
    [ellipse(260, 260, 190, 200, True), ellipse(260, 260, 100, 110, False)],
)
# 12 tail (unmapped component for the composite g)
tail_glyph = glyph("tail", None, 600,
                   [poly((0, 0), (120, 0), (120, 420), (0, 420))])
# 13 g: composite of o at the origin plus a scaled tail below the baseline.
glyph("g", 0x67, 520,
      {"components": [
          {"gid": o_small, "dx": 0, "dy": 0},
          {"gid": tail_glyph, "dx": 170, "dy": -260, "scale": 0.5},
      ]})


def to_f2dot14(v):
    return int(round(v * 16384))


def encode_simple(contours):
    pts = [p for c in contours for p in c]
    xs = [p[0] for p in pts]
    ys = [p[1] for p in pts]
    out = bytearray()
    out += struct.pack(">hhhhh", len(contours), min(xs), min(ys), max(xs), max(ys))
    end = -1
    for c in contours:
        end += len(c)
        out += struct.pack(">H", end)
    out += struct.pack(">H", 0)  # no instructions
    px = py = 0
    flags = bytearray()
    xd = bytearray()
    yd = bytearray()
    for x, y, on in pts:
        f = 1 if on else 0
        if x == px:
            f |= 0x10  # X_IS_SAME_OR_POSITIVE_X_SHORT_VECTOR, not short: same x
        else:
            xd += struct.pack(">h", x - px)
        if y == py:
            f |= 0x20
        else:
            yd += struct.pack(">h", y - py)
        flags.append(f)
        px, py = x, y
    out += flags + xd + yd
    return bytes(out)


def encode_composite(contours, glyphs):
    comps = contours["components"]
    (x0, x1), (y0, y1) = glyph_bbox(contours, glyphs)
    out = bytearray()
    out += struct.pack(">hhhhh", -1, int(round(x0)), int(round(y0)), int(round(x1)), int(round(y1)))
    for i, comp in enumerate(comps):
        flags = 0x0001 | 0x0002  # ARG_1_AND_2_ARE_WORDS | ARGS_ARE_XY_VALUES
        if i + 1 < len(comps):
            flags |= 0x0020  # MORE_COMPONENTS
        if "scale" in comp:
            flags |= 0x0008  # WE_HAVE_A_SCALE
        out += struct.pack(">HHhh", flags, comp["gid"], comp["dx"], comp["dy"])
        if "scale" in comp:
            out += struct.pack(">h", to_f2dot14(comp["scale"]))
    return bytes(out)


def glyph_bbox(contours, glyphs, depth=0):
    if depth > 8:
        raise ValueError("composite loop")
    if isinstance(contours, dict):
        xs, ys = [], []
        for comp in contours["components"]:
            s = comp.get("scale", 1.0)
            (cx0, cx1), (cy0, cy1) = glyph_bbox(glyphs[comp["gid"]]["contours"], glyphs, depth + 1)
            xs += [int(round(cx0 * s + comp["dx"])), int(round(cx1 * s + comp["dx"]))]
            ys += [int(round(cy0 * s + comp["dy"])), int(round(cy1 * s + comp["dy"]))]
        return (min(xs), max(xs)), (min(ys), max(ys))
    pts = [p for c in contours for p in c]
    return (min(p[0] for p in pts), max(p[0] for p in pts)), \
           (min(p[1] for p in pts), max(p[1] for p in pts))


def build_glyf(glyphs):
    glyf = bytearray()
    offsets = []
    for g in glyphs:
        while len(glyf) % 4:
            glyf.append(0)
        offsets.append(len(glyf))
        c = g["contours"]
        if isinstance(c, dict):
            glyf += encode_composite(c, glyphs)
        elif c:
            glyf += encode_simple(c)
    offsets.append(len(glyf))
    return bytes(glyf), offsets


def build_cmap(mapping):
    # Format 4 for the BMP subset, with one segment per mapped code point.
    bmp = sorted((cp, gid) for cp, gid in mapping.items() if cp <= 0xFFFF)
    bmp.append((0xFFFF, 0))
    seg = len(bmp)
    seg2 = seg * 2
    entry_selector = seg.bit_length() - 1
    search_range = 2 * (1 << entry_selector)
    range_shift = seg2 - search_range
    ends = b"".join(struct.pack(">H", cp) for cp, _ in bmp)
    starts = b"".join(struct.pack(">H", cp) for cp, _ in bmp)
    deltas = b"".join(
        struct.pack(">H", (gid - cp) & 0xFFFF) if cp != 0xFFFF else struct.pack(">H", 1)
        for cp, gid in bmp)
    ranges = b"".join(struct.pack(">H", 0) for _ in bmp)
    f4 = struct.pack(">HHHHHHH", 4, 0, 0, seg2, search_range, entry_selector, range_shift)
    f4 += ends + struct.pack(">H", 0) + starts + deltas + ranges
    f4 = f4[:2] + struct.pack(">H", len(f4)) + f4[4:]
    # Format 12 for all mapped code points.
    groups = []
    for cp, gid in sorted(mapping.items()):
        if groups and cp == groups[-1][1] + 1 and gid == groups[-1][2] + (cp - groups[-1][0]):
            groups[-1][1] = cp
        else:
            groups.append([cp, cp, gid])
    f12 = struct.pack(">HHIII", 12, 0, 16 + 12 * len(groups), 0, len(groups))
    for s, e, g in groups:
        f12 += struct.pack(">III", s, e, g)
    header_len = 4 + 8 * 2
    off4 = header_len
    off12 = off4 + len(f4)
    if off12 % 4:
        off12 += 4 - off12 % 4
    table = struct.pack(">HH", 0, 2)
    table += struct.pack(">HHI", 3, 1, off4)
    table += struct.pack(">HHI", 3, 10, off12)
    table += f4
    while len(table) < off12:
        table += b"\0"
    table += f12
    return table


def checksum(data):
    data = data + b"\0" * (-len(data) % 4)
    return sum(struct.unpack(">%dI" % (len(data) // 4), data)) & 0xFFFFFFFF


def build(glyphs):
    glyf, offsets = build_glyf(glyphs)
    loca = b"".join(struct.pack(">I", o) for o in offsets)
    mapping = {g["cp"]: gid for gid, g in enumerate(glyphs) if g["cp"] is not None}
    # One non-BMP alias for T, so cmap format 12 is exercised beyond the BMP.
    mapping[0x1D40D] = next(gid for gid, g in enumerate(glyphs) if g["name"] == "T")
    cmap = build_cmap(mapping)
    n = len(glyphs)
    hmtx = b"".join(struct.pack(">Hh", g["advance"], 0) for g in glyphs)
    boxes = [glyph_bbox(g["contours"], glyphs) for g in glyphs if g["contours"]]
    xmin = min(b[0][0] for b in boxes)
    xmax = max(b[0][1] for b in boxes)
    ymin = min(b[1][0] for b in boxes)
    ymax = max(b[1][1] for b in boxes)
    head = bytearray(54)
    struct.pack_into(">IIIIHHQQhhhhHHhhh", head, 0,
                     0x00010000, 0x00010000, 0, 0x5F0F3CF5, 0, UNITS, 0, 0,
                     xmin, ymin, xmax, ymax, 0, 8, 2, 1, 0)
    hhea = struct.pack(">IhhhHhhhhhhhhhhhH", 0x00010000, 800, -200, 0,
                       max(g["advance"] for g in glyphs), xmin, 0, xmax,
                       1, 0, 0, 0, 0, 0, 0, 0, n)
    maxp = struct.pack(">IH", 0x00010000, n) + b"\0" * 26
    names = {"ZelqaTest": 1}
    name = struct.pack(">HHH", 0, 1, 6)
    data = "ZelqaTest".encode("utf-16-be")
    name += struct.pack(">HHHHHH", 3, 1, 0x0409, 1, len(data), 0) + data
    post = struct.pack(">IIhhIIIII", 0x00030000, 0, -100, 50, 0, 0, 0, 0, 0)
    tables = {
        b"cmap": cmap, b"glyf": glyf, b"head": bytes(head), b"hhea": hhea,
        b"hmtx": hmtx, b"loca": loca, b"maxp": maxp, b"name": name, b"post": post,
    }
    return assemble(tables)


def assemble(tables):
    tags = sorted(tables)
    n = len(tags)
    entry_selector = n.bit_length() - 1
    search_range = 16 * (1 << entry_selector)
    header = struct.pack(">IHHHH", 0x00010000, n, search_range, entry_selector, n * 16 - search_range)
    offset = 12 + 16 * n
    records = b""
    body = b""
    for tag in tags:
        data = tables[tag]
        records += struct.pack(">4sIII", tag, checksum(data), offset, len(data))
        pad = -len(data) % 4
        body += data + b"\0" * pad
        offset += len(data) + pad
    font = bytearray(header + records + body)
    # Font checksum adjustment, patched into head.checkSumAdjustment.
    total = checksum(bytes(font))
    adjustment = (0xB1B0AFBA - total) & 0xFFFFFFFF
    for tag in tags:
        if tag == b"head":
            rec = 12 + 16 * tags.index(tag)
            head_off = struct.unpack_from(">I", font, rec + 8)[0]
            struct.pack_into(">I", font, head_off + 8, adjustment)
            break
    return bytes(font)


if __name__ == "__main__":
    data = build(GLYPHS)
    OUT.write_bytes(data)
    print(f"{len(GLYPHS)} glyphs, {len(data)} bytes -> {OUT.name}")
