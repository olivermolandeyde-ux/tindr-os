# SPDX-License-Identifier: Apache-2.0
"""Redraws 2, 4, 6 and 9 of Fjord Sans in its three weights and centres the 1: run figures.py <font folder>.

Needs fontTools and skia-pathops. The strokes are centre lines with a width that is the
upright one where they run up and down and the flat one where they run sideways.
"""
import math
import sys

from pathops import Path, PathOp, op
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

CAP, OVER = 700, 12
# Upright and flat stroke of each weight, as the other figures have them.
WEIGHTS = {"Thin": (32, 28), "Regular": (78, 64), "Bold": (130, 102)}


def polygon(points):
    path = Path()
    pen = path.getPen()
    pen.moveTo(points[0])
    for p in points[1:]:
        pen.lineTo(p)
    pen.closePath()
    return path


def rect(x0, y0, x1, y1):
    return polygon([(x0, y0), (x1, y0), (x1, y1), (x0, y1)])


def union(*paths):
    out = Path()
    for p in paths:
        out = op(out, p, PathOp.UNION, fix_winding=True)
    return out


def stroke(line, upright, flat):
    """The outline of a stroke along `line`, its ends cut square to it."""
    left, right = [], []
    for i, (x, y) in enumerate(line):
        ax, ay = line[max(i - 1, 0)]
        bx, by = line[min(i + 1, len(line) - 1)]
        length = math.hypot(bx - ax, by - ay) or 1.0
        nx, ny = -(by - ay) / length, (bx - ax) / length
        half = math.hypot(upright * nx, flat * ny) / 2
        left.append((x + nx * half, y + ny * half))
        right.append((x - nx * half, y - ny * half))
    return polygon(left + right[::-1])


def arc(cx, cy, rx, ry, start, stop, steps=48):
    out = []
    for i in range(steps + 1):
        a = math.radians(start + (stop - start) * i / steps)
        out.append((cx + rx * math.cos(a), cy + ry * math.sin(a)))
    return out


def cubic(p0, p1, p2, p3, steps=48):
    out = []
    for i in range(steps + 1):
        t = i / steps
        m = 1 - t
        out.append(tuple(m**3 * p0[k] + 3 * m * m * t * p1[k] + 3 * m * t * t * p2[k] + t**3 * p3[k]
                         for k in (0, 1)))
    return out


def two(wf, hf):
    left, right = 65, 535
    rx = (right - left) / 2 - wf / 2 - 8
    ry = 190
    cx, cy = 300, CAP + OVER - ry - hf / 2
    foot = (left + wf * 0.74, hf * 0.6)
    # Where the straight stroke leaves the bowl: the angle at which the tangent of the
    # ellipse points at the foot.
    def off_tangent(degrees):
        a = math.radians(degrees)
        along = math.atan2(ry * math.cos(a), -rx * math.sin(a))
        to_foot = math.atan2(cy + ry * math.sin(a) - foot[1], cx + rx * math.cos(a) - foot[0])
        return abs(math.sin(along - to_foot))

    best = min((a / 10 for a in range(-800, 200)), key=off_tangent)
    bowl = arc(cx, cy, rx, ry, 165, best)
    end = bowl[-1]
    down = [(end[0] + (foot[0] - end[0]) * i / 40, end[1] + (foot[1] - end[1]) * i / 40)
            for i in range(1, 41)]
    return union(stroke(bowl + down, wf, hf), rect(left, 0, right, hf))


def four(wf, hf):
    stem, right, low = 380, 545, 175
    s0, s1 = stem - wf / 2, stem + wf / 2
    xl = 50
    top = CAP
    # The slanting stroke from the left end of the bar to the top of the stem.
    run, rise = s0 - xl, top - (low + hf)
    wide = wf * 0.96 * math.hypot(run, rise) / rise
    outer = polygon([(xl, low), (xl, low + hf), (s0, top), (s1, top), (s1, low + hf),
                     (right, low + hf), (right, low), (s1, low), (s1, 0), (s0, 0), (s0, low)])
    a = (xl + wide, low + hf)
    b = (s0, low + hf + (s0 - (xl + wide)) * rise / run)
    hole = polygon([a, b, (s0, low + hf)])
    return op(outer, hole, PathOp.DIFFERENCE, fix_winding=True)


def nine(wf, hf):
    cx, rx, ry = 300, 236, 232
    cy = CAP + OVER - ry
    bowl = op(oval(cx, cy, rx, ry), oval(cx, cy, rx - wf, ry - hf), PathOp.DIFFERENCE,
              fix_winding=True)
    x = cx + rx - wf / 2
    tail = cubic((x, cy), (x, cy - 250), (x - 110, hf / 2), (cx - 120, hf / 2))
    return union(bowl, stroke(tail, wf, hf))


def oval(cx, cy, rx, ry):
    return polygon(arc(cx, cy, rx, ry, 0, 360, 96)[:-1])


def turned(path, cx, cy):
    out = Path()
    pen = out.getPen()
    for verb, points in path.segments:
        moved = [(2 * cx - x, 2 * cy - y) for x, y in points]
        getattr(pen, verb)(*moved)
    return out


folder = sys.argv[1]
for weight, (wf, hf) in WEIGHTS.items():
    file = f"{folder}/FjordSans-{weight}.otf"
    font = TTFont(file)
    glyphs, cmap = font.getGlyphSet(), font.getBestCmap()
    top = font["CFF "].cff.topDictIndex[0]
    n = nine(wf, hf)
    for char, shape in [("2", two(wf, hf)), ("4", four(wf, hf)), ("9", n),
                        ("6", turned(n, 300, CAP / 2))]:
        name = cmap[ord(char)]
        width = glyphs[name].width
        x0, _, x1, _ = shape.bounds
        dx = round((width - (x1 - x0)) / 2 - x0)
        old = top.CharStrings[name]
        pen = T2CharStringPen(width, glyphs)
        for verb, points in shape.segments:
            moved = [(round(x + dx), round(y)) for x, y in points]
            getattr(pen, verb)(*moved)
        top.CharStrings[name] = pen.getCharString(private=old.private,
                                                  globalSubrs=old.globalSubrs)
        boxed = BoundsPen(glyphs)
        for verb, points in shape.segments:
            getattr(boxed, verb)(*points)
        font["hmtx"][name] = (width, round(x0 + dx))
    font.save(file)

# The one has a foot and a flag to the left of its stem: it is moved so that the whole of
# it stands in the middle of its width, as the other figures do.
for weight in WEIGHTS:
    file = f"{folder}/FjordSans-{weight}.otf"
    font = TTFont(file)
    glyphs = font.getGlyphSet()
    name = font.getBestCmap()[ord("1")]
    width = glyphs[name].width
    boxed = BoundsPen(glyphs)
    glyphs[name].draw(boxed)
    x0, _, x1, _ = boxed.bounds
    dx = round((width - (x1 - x0)) / 2 - x0)
    if dx:
        top = font["CFF "].cff.topDictIndex[0]
        old = top.CharStrings[name]
        pen = T2CharStringPen(width, glyphs)
        glyphs[name].draw(TransformPen(pen, (1, 0, 0, 1, dx, 0)))
        top.CharStrings[name] = pen.getCharString(private=old.private,
                                                  globalSubrs=old.globalSubrs)
        font["hmtx"][name] = (width, round(x0 + dx))
        font.save(file)
