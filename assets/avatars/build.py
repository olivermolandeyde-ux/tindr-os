#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Makes the small pictures a user can have from design/avatars/source.

Writes zelqa-avatars-96.rgb: 96x96 RGB each, one after another, cut to the coloured
circle of the source; who draws one rounds it. Needs Pillow.
"""
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[1] / "design" / "avatars" / "source"
# In the order of the settings app's list.
NAMES = ["22-rev", "23-ugle", "24-isbjorn", "25-lundefugl", "26-elg", "27-hval"]

out = b""
for name in NAMES:
    picture = Image.open(SOURCE / f"{name}.jpg").convert("RGB")
    side = picture.width
    # The circle fills the middle three quarters; a pixel inside its edge.
    edge = round(side * 0.127)
    circle = picture.crop((edge, edge, side - edge, side - edge))
    out += circle.resize((96, 96), Image.LANCZOS).tobytes()
(HERE / "zelqa-avatars-96.rgb").write_bytes(out)
