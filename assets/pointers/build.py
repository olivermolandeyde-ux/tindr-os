#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Cuts the arrow out of the owner's pointer sheet (design/icons/source/14-pekere.jpg).

Writes zelqa-arrow-64.rgba: 64x64 RGBA with the tip at the top left. Needs Pillow.
"""
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
SHEET = HERE.parents[1] / "design" / "icons" / "source" / "14-pekere.jpg"

sheet = Image.open(SHEET).convert("RGBA")
# The arrow is the first of three pictures in the upper half.
part = sheet.crop((0, 0, sheet.width // 3, sheet.height // 2))
out = []
for r, g, b, _ in part.getdata():
    spill = g - max(r, b)
    alpha = 255 if spill <= 20 else 0 if spill >= 110 else (110 - spill) * 255 // 90
    out.append((r, min(g, max(r, b)) if spill > 0 else g, b, alpha))
part.putdata(out)
cut = part.crop(part.getchannel("A").point(lambda v: 255 if v > 128 else 0).getbbox())
side = max(cut.size)
square = Image.new("RGBA", (side, side))
square.paste(cut, (0, 0))
small = square.convert("RGBa").resize((64, 64), Image.LANCZOS).convert("RGBA")
(HERE / "zelqa-arrow-64.rgba").write_bytes(small.tobytes())
