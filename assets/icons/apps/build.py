#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Makes the app icon sheet from the owner's icons.

build.py                 writes ../zelqa-apps.rgba from the pictures here
build.py <folder>        first makes those pictures from the owner's icon_NN.png
"""
import sys
from pathlib import Path

from PIL import Image

HERE = Path(__file__).parent
# The owner's number for each icon, by what it shows.
OWNER = {
    "files": 28, "photos": 30, "play": 31, "browser": 33, "terminal": 34,
    "settings": 35, "calendar": 36, "camera": 37, "editor": 39, "calculator": 40,
    "monitor": 41, "tasks": 42, "clock": 43, "notes": 44, "mail": 45, "shop": 47,
    "messages": 48, "document": 50, "images": 51, "video": 52, "archive": 56,
}
# The sheet, in the order of `Glyph::tile` in crates/zelqa-desktop/src/look.rs.
SHEET = ["files", "terminal", "editor", "images", "monitor", "calculator", "settings",
         "browser", "document"]
SIDE = 128

if len(sys.argv) > 1:
    for name, number in OWNER.items():
        picture = Image.open(Path(sys.argv[1]) / f"icon_{number}.png").convert("RGBA")
        # Two of them are smaller than the rest on their canvas: cut to the tile itself.
        tile = picture.getchannel("A").point(lambda v: 255 if v > 128 else 0).getbbox()
        picture.crop(tile).resize((256, 256), Image.LANCZOS).save(HERE / f"{name}.png", optimize=True)

sheet = Image.new("RGBA", (SIDE * len(SHEET), SIDE))
for i, name in enumerate(SHEET):
    sheet.paste(Image.open(HERE / f"{name}.png").resize((SIDE, SIDE), Image.LANCZOS), (i * SIDE, 0))
(HERE.parent / "zelqa-apps.rgba").write_bytes(sheet.tobytes())
# The browser's mark on its start page: the white drawing of its icon without the tile
# behind it, as one byte of cover per pixel, so that it takes the colour of the text.
tile = Image.open(HERE / "browser.png").convert("RGBA")
# The tile is blue, with next to no red; the drawing is white. Its bright rim is left out.
red = tile.getchannel("R").crop((16, 16, 240, 240))
cover = red.point(lambda v: max(0, min(255, (v - 70) * 255 // 170)))
left, top, right, bottom = cover.point(lambda v: 255 if v > 40 else 0).getbbox()
side = max(right - left, bottom - top) + 4
square = Image.new("L", (side, side), 0)
square.paste(cover.crop((left, top, right, bottom)),
             ((side - (right - left)) // 2, (side - (bottom - top)) // 2))
(HERE.parent / "zelqa-browser-mark.a8").write_bytes(square.resize((192, 192), Image.LANCZOS).tobytes())
