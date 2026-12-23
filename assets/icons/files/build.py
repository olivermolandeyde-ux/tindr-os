#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Makes the sheet of file and folder pictures from design/icons/source (on green).

Writes ../zelqa-files.rgba: 64x64 RGBA pictures side by side, in the order of SHEET,
which crates/zelqa-varde/src/paint.rs repeats. Needs Pillow.
"""
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[2] / "design" / "icons" / "source"
SHEET = ["01-mappe", "02-tekst", "03-bilde", "04-musikk", "05-video", "06-zip", "07-app",
         "08-mappe-nedlastinger", "09-mappe-apper", "10-mappe-bilder", "11-mappe-foto",
         "20-papirkurv-tom", "21-papirkurv-full"]
SIDE = 64


def keyed(name):
    """The picture with the green ground made clear, and no green left in its edges."""
    picture = Image.open(SOURCE / f"{name}.jpg").convert("RGBA")
    out = []
    for r, g, b, _ in picture.getdata():
        spill = g - max(r, b)
        alpha = 255 if spill <= 20 else 0 if spill >= 110 else (110 - spill) * 255 // 90
        out.append((r, min(g, max(r, b)) if spill > 0 else g, b, alpha))
    picture.putdata(out)
    return picture


def solid(picture):
    return picture.getchannel("A").point(lambda v: 255 if v > 128 else 0).getbbox()


pictures = {name: keyed(name) for name in SHEET}
# The folders are one folder with different signs: cut them all alike, so that they
# stand on the same line.
folder = solid(pictures["01-mappe"])
sheet = Image.new("RGBA", (SIDE * len(SHEET), SIDE))
for i, name in enumerate(SHEET):
    box = folder if "mappe" in name else solid(pictures[name])
    cut = pictures[name].crop(box)
    side = max(cut.size)
    square = Image.new("RGBA", (side, side))
    square.paste(cut, ((side - cut.width) // 2, (side - cut.height) // 2))
    # Premultiplied while shrinking, so that clear pixels give no colour to the edges.
    small = square.convert("RGBa").resize((SIDE, SIDE), Image.LANCZOS).convert("RGBA")
    sheet.paste(small, (i * SIDE, 0))
(HERE.parent / "zelqa-files.rgba").write_bytes(sheet.tobytes())
