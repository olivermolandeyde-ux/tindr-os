#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Makes the text faces in this folder and in ../jetbrains-mono from the upstream variable
fonts (SIL OFL 1.1, https://github.com/google/fonts): one fixed weight for each file, only
the letters ZELQA can use, no hinting, and outlines as CFF, which is what
crates/zelqa-font/src/otf_parser.rs reads.

Usage: build.py UPSTREAM_DIR FONTS_DIR   (needs fontTools; the results are checked in)
"""
import sys
from pathlib import Path

from fontTools import subset
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

LETTERS = [
    *range(0x20, 0x7F), *range(0xA0, 0x180), 0x2010, 0x2011, 0x2013, 0x2014, 0x2018, 0x2019,
    0x201A, 0x201C, 0x201D, 0x201E, 0x2020, 0x2022, 0x2026, 0x2030, 0x2039, 0x203A, 0x20AC,
    0x2122, 0x2190, 0x2191, 0x2192, 0x2193, 0x2212, 0x2248, 0x2260, 0x2264, 0x2265, 0x25CF,
]
FACES = [
    ("SourceSerif4.ttf", "source-serif/SourceSerif4-Regular", {"wght": 400, "opsz": 14}),
    ("SourceSerif4.ttf", "source-serif/SourceSerif4-Bold", {"wght": 700, "opsz": 14}),
    ("SourceSerif4-Italic.ttf", "source-serif/SourceSerif4-Italic", {"wght": 400, "opsz": 14}),
    ("JetBrainsMono.ttf", "jetbrains-mono/JetBrainsMono-Regular", {"wght": 400}),
    ("JetBrainsMono.ttf", "jetbrains-mono/JetBrainsMono-Bold", {"wght": 700}),
]


def main(upstream: Path, out: Path) -> None:
    for source, name, axes in FACES:
        font = instantiateVariableFont(TTFont(upstream / source), axes)
        options = subset.Options()
        options.layout_features = []
        options.hinting = False
        options.glyph_names = True
        cut = subset.Subsetter(options)
        cut.populate(unicodes=LETTERS)
        cut.subset(font)
        shapes = font.getGlyphSet()
        order = font.getGlyphOrder()
        drawn = {}
        for glyph in order:
            pen = T2CharStringPen(shapes[glyph].width, shapes)
            shapes[glyph].draw(pen)
            drawn[glyph] = pen.getCharString(optimize=False)
        family = name.split("/")[1]
        made = FontBuilder(font["head"].unitsPerEm, isTTF=False)
        made.setupGlyphOrder(order)
        made.setupCharacterMap(font.getBestCmap())
        made.setupCFF(family, {"FullName": family}, drawn, {})
        made.setupHorizontalMetrics({g: (font["hmtx"][g][0], font["hmtx"][g][1]) for g in order})
        made.setupHorizontalHeader(ascent=font["hhea"].ascent, descent=font["hhea"].descent)
        notes = {n: font["name"].getDebugName(i) or "" for n, i in
                 [("copyright", 0), ("licenseDescription", 13), ("licenseInfoURL", 14)]}
        made.setupNameTable({"familyName": family, "styleName": "Regular", **notes})
        made.setupOS2()
        made.setupPost()
        path = out / f"{name}.otf"
        path.parent.mkdir(exist_ok=True)
        made.save(path)
        print(path, path.stat().st_size, len(font.getBestCmap()))


main(Path(sys.argv[1]), Path(sys.argv[2]))
