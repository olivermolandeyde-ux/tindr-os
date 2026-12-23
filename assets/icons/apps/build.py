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
