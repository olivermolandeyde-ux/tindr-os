#!/usr/bin/env python3
"""Rendrer preview.png fra FjordSans-Regular.otf"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

D = Path(__file__).parent
f = lambda s: ImageFont.truetype(str(D / "FjordSans-Regular.otf"), s)
lines = [
    (110, "Fjord Sans"),
    (54, "ABCDEFGHIJKLMNOPQRSTUVWXYZÆØÅ"),
    (54, "abcdefghijklmnopqrstuvwxyzæøå"),
    (54, "0123456789 .,:;!?-'\"()/+=_"),
    (40, "Innstillinger  Filer  Nettverk  Batteri 87%"),
    (40, "Hvordan går det? Ærlig talt: kjempebra."),
    (26, "Systemoppdatering 14.2 er klar. Start på nytt for å fullføre."),
]
img = Image.new("RGB", (1800, 760), "#F4F6F7")
d = ImageDraw.Draw(img)
y = 40
for size, text in lines:
    d.text((60, y), text, font=f(size), fill="#14181C")
    y += int(size * 1.45)
img.save(D / "preview.png")
print("preview.png")
