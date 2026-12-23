#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Puts the owner's wallpapers in place: build.py <folder with titan.jpg, gull.jpg, ...>

A baseline JPEG no larger than the decoder takes is copied as it is; anything else is
scaled and encoded again. Then the small pictures in Settings are made from the result.
"""
import shutil
import sys
from pathlib import Path

from PIL import Image

HERE = Path(__file__).parent
# In the order of `look::WALLPAPERS`.
NAMES = ["gull", "titan", "honning", "fjell", "krom", "natt", "dag", "reinsdyr", "rorbuer",
         "bjork", "isbre", "midnattsol"]
MAX_PIXELS = 4_194_304  # zelqa_jpeg::MAX_PIXELS

for name in NAMES if len(sys.argv) > 1 else []:
    source = next(Path(sys.argv[1]).glob(f"{name}.*"))
    picture = Image.open(source)
    target = HERE / f"zelqa-{name}.jpg"
    fits = picture.width * picture.height <= MAX_PIXELS
    if picture.format == "JPEG" and fits and not picture.info.get("progressive"):
        shutil.copyfile(source, target)
        continue
    if not fits:
        part = (MAX_PIXELS / (picture.width * picture.height)) ** 0.5
        size = (int(picture.width * part), int(picture.height * part))
        picture = picture.resize(size, Image.LANCZOS)
    picture.convert("RGB").save(target, quality=92, progressive=False)

thumbs = b""
for name in NAMES:
    picture = Image.open(HERE / f"zelqa-{name}.jpg").convert("RGB")
    w = min(picture.width, picture.height * 8 // 5)
    h = min(picture.height, picture.width * 5 // 8)
    x, y = (picture.width - w) // 2, (picture.height - h) // 2
    thumbs += picture.crop((x, y, x + w, y + h)).resize((112, 70), Image.LANCZOS).tobytes()
(HERE / "zelqa-thumbs-112x70.rgb").write_bytes(thumbs)
