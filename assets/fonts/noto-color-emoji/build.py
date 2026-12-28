#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Makes NotoColorEmoji.ttf from the font as Google publishes it (WOFF2, COLR version 1).

Run on the host, with `fonttools` and `brotli`: build.py noto-color-emoji.woff2
Only the tables ZELQA reads are kept, and their contents are not changed.
"""
import sys
from pathlib import Path

from fontTools.ttLib import TTFont

KEPT = {"head", "hhea", "maxp", "hmtx", "cmap", "loca", "glyf", "COLR", "CPAL", "GSUB", "name"}

font = TTFont(sys.argv[1])
for tag in [t for t in font.keys() if t not in KEPT and t != "GlyphOrder"]:
    del font[tag]
# One list of letters is enough: the largest.
cmap = font["cmap"]
cmap.tables = [t for t in cmap.tables if t.format == 12][:1]
# Plain wrapping: ZELQA reads the tables where they lie.
font.flavor = None
font.recalcTimestamp = False
font.save(Path(__file__).with_name("NotoColorEmoji.ttf"))
