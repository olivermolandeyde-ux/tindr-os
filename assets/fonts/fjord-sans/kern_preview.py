#!/usr/bin/env python3
"""Før/etter kerning -> kern_preview.png (HarfBuzz-posisjoner, PIL tegner)"""
from pathlib import Path
import uharfbuzz as hb
from PIL import Image, ImageDraw, ImageFont

D = Path(__file__).parent
OTF = str(D / "FjordSans-Regular.otf")
blob = hb.Blob.from_file_path(OTF); face = hb.Face(blob); font = hb.Font(face)
upm = face.upem

def draw_line(d, x, y, text, size, kern):
    buf = hb.Buffer(); buf.add_str(text); buf.guess_segment_properties()
    hb.shape(font, buf, {"kern": kern})
    pil = ImageFont.truetype(OTF, size)
    for info, pos, ch in zip(buf.glyph_infos, buf.glyph_positions, text):
        d.text((x + pos.x_offset * size / upm, y), ch, font=pil, fill="#14181C", anchor="ls")
        x += pos.x_advance * size / upm

samples = ["AVTALE Yoga", "To Vy, Tøyen.", "LYKKE «Tårn»", "PAF Forsøk"]
img = Image.new("RGB", (1800, 160 * len(samples) + 80), "#F4F6F7")
d = ImageDraw.Draw(img)
lab = ImageFont.truetype(OTF, 28)
d.text((60, 30), "uten kerning", font=lab, fill="#8A9399")
d.text((930, 30), "med kerning", font=lab, fill="#8A9399")
for i, t in enumerate(samples):
    y = 170 + i * 160
    draw_line(d, 60, y, t, 110, False)
    draw_line(d, 930, y, t, 110, True)
img.save(D / "kern_preview.png")
print("kern_preview.png")
