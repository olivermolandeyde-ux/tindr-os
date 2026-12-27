#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Makes the three faces in this folder from Inter's static OpenType files (SIL OFL 1.1,
https://github.com/rsms/inter): only the letters ZELQA can use, scaled to 1000 units to the
em as the other faces are, no hinting.

Usage: build.py UPSTREAM_DIR FONTS_DIR   (needs fontTools; the results are checked in)
"""
import sys
from pathlib import Path

from fontTools import subset
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

LETTERS = [
    *range(0x20, 0x7F), *range(0xA0, 0x180), 0x2010, 0x2011, 0x2013, 0x2014, 0x2018, 0x2019,
    0x201A, 0x201C, 0x201D, 0x201E, 0x2020, 0x2022, 0x2026, 0x2030, 0x2039, 0x203A, 0x20AC,
    0x2122, 0x2190, 0x2191, 0x2192, 0x2193, 0x2212, 0x2248, 0x2260, 0x2264, 0x2265, 0x25CF,
]
FACES = [("Inter-Regular.otf", "Inter-Regular"), ("Inter-SemiBold.otf", "Inter-Bold"),
         ("Inter-Bold.otf", "Inter-Heavy")]


def main(upstream: Path, out: Path) -> None:
    for source, name in FACES:
        font = TTFont(upstream / source)
        scale = 1000 / font["head"].unitsPerEm
        options = subset.Options()
        options.layout_features = []
        options.hinting = False
        options.glyph_names = True
        cut = subset.Subsetter(options)
        cut.populate(unicodes=LETTERS)
        cut.subset(font)
        shapes = font.getGlyphSet()
        order = font.getGlyphOrder()
        drawn, metrics = {}, {}
        for glyph in order:
            record = DecomposingRecordingPen(shapes)
            shapes[glyph].draw(record)
            wide = round(shapes[glyph].width * scale)
            pen = T2CharStringPen(wide, None, roundTolerance=0.5)
            record.replay(TransformPen(pen, (scale, 0, 0, scale, 0, 0)))
            drawn[glyph] = pen.getCharString(optimize=False)
            metrics[glyph] = (wide, round(font["hmtx"][glyph][1] * scale))
        made = FontBuilder(1000, isTTF=False)
        made.setupGlyphOrder(order)
        made.setupCharacterMap(font.getBestCmap())
        made.setupCFF(name, {"FullName": name}, drawn, {})
        made.setupHorizontalMetrics(metrics)
        made.setupHorizontalHeader(ascent=round(font["hhea"].ascent * scale),
                                   descent=round(font["hhea"].descent * scale))
        notes = {n: font["name"].getDebugName(i) or "" for n, i in
                 [("copyright", 0), ("licenseDescription", 13), ("licenseInfoURL", 14)]}
        made.setupNameTable({"familyName": name, "styleName": "Regular", **notes})
        made.setupOS2()
        made.setupPost()
        path = out / f"{name}.otf"
        made.save(path)
        print(path, path.stat().st_size, len(font.getBestCmap()))


main(Path(sys.argv[1]), Path(sys.argv[2]))
