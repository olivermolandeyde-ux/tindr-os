# SPDX-License-Identifier: Apache-2.0
"""Makes the small fonts the tests read. Needs fonttools and brotli on the host.

    python3 build.py

The shapes are ZELQA's own: a box, a ring with bends, and an accent on a box. `glider`
goes from weight 100 to 900, `ways` is as wide and as large as is wanted, and `strings` has the outlines of the other kind.
"""
import brotli
from fontTools.designspaceLib import DesignSpaceDocument, AxisDescriptor, SourceDescriptor
from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools import varLib

ORDER = [".notdef", "space", "A", "O", "acute", "Aacute", "V", "Aheavy"]
CMAP = {32: "space", 65: "A", 79: "O", 0xC1: "Aacute", 86: "V", 0x1F600: "O"}
FEA = """
feature kern { pos A V -80; pos [V] [A Aacute] -60; } kern;
"""


def box(pen, x0, y0, x1, y1):
    pen.moveTo((x0, y0))
    for p in ((x0, y1), (x1, y1), (x1, y0)):
        pen.lineTo(p)
    pen.closePath()


def ring(pen, r):
    # Points off the outline only: it begins between two of them.
    pen.qCurveTo((300 - r, 350 - r), (300 - r, 350 + r), (300 + r, 350 + r), (300 + r, 350 - r), None)
    pen.closePath()


def points(wide, fea=FEA):
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder(ORDER)
    fb.setupCharacterMap(CMAP)
    glyphs = {}
    for name in ORDER:
        pen = TTGlyphPen(glyphs)
        if name in ("A", "V", "Aheavy"):
            box(pen, 50, 0, 50 + wide + (7 if name == "Aheavy" else 0), 700)
        elif name == "O":
            ring(pen, 250)
            box(pen, 280, 320, 320, 380)
        elif name == "acute":
            box(pen, 0, 0, 100, 60)
        elif name == "Aacute":
            pen.addComponent("A", (1, 0, 0, 1, 0, 0))
            pen.addComponent("acute", (0.5, 0, 0, 1, 100, 720))
        glyphs[name] = pen.glyph()
    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics({n: (100 + wide if n != "space" else 250, 50) for n in ORDER})
    fb.setupHorizontalHeader(ascent=800, descent=-200)
    fb.setupNameTable({"familyName": "Zelqa Test", "styleName": "Regular"})
    fb.setupOS2()
    fb.setupPost()
    addOpenTypeFeaturesFromString(fb.font, fea)
    return fb.font


def strings():
    fb = FontBuilder(1000, isTTF=False)
    fb.setupGlyphOrder(ORDER)
    fb.setupCharacterMap(CMAP)
    each = {}
    for name in ORDER:
        pen = T2CharStringPen(500, None)
        if name in ("A", "V", "Aheavy", "Aacute"):
            box(pen, 50, 0, 450, 700)
        elif name == "O":
            pen.moveTo((50, 350))
            pen.curveTo((50, 490), (160, 600), (300, 600))
            pen.curveTo((440, 600), (550, 490), (550, 350))
            pen.curveTo((550, 210), (440, 100), (300, 100))
            pen.curveTo((160, 100), (50, 210), (50, 350))
            pen.closePath()
        each[name] = pen.getCharString()
    fb.setupCFF("ZelqaTest", {}, each, {})
    fb.setupHorizontalMetrics({n: (500, 50) for n in ORDER})
    fb.setupHorizontalHeader(ascent=800, descent=-200)
    fb.setupNameTable({"familyName": "Zelqa Test", "styleName": "Regular"})
    fb.setupOS2()
    fb.setupPost()
    return fb.font


def glider():
    space = DesignSpaceDocument()
    axis = AxisDescriptor()
    axis.name, axis.tag = "Weight", "wght"
    axis.minimum, axis.default, axis.maximum = 100, 400, 900
    axis.map = [(100, 100), (400, 400), (650, 500), (900, 900)]
    space.addAxis(axis)
    for weight, wide in ((100, 100), (400, 400), (900, 800)):
        source = SourceDescriptor()
        source.font, source.location = points(wide), {"Weight": weight}
        space.addSource(source)
    from fontTools.designspaceLib import RuleDescriptor

    rule = RuleDescriptor()
    rule.name = "heavy"
    rule.conditionSets = [[{"name": "Weight", "minimum": 700, "maximum": 900}]]
    rule.subs = [("A", "Aheavy")]
    space.addRule(rule)
    return varLib.build(space)[0]


def ways():
    # As wide as is wanted, and other shapes in large letters. Pairs change along.
    space = DesignSpaceDocument()
    for name, tag, ends in (("Width", "wdth", (50, 100, 200)), ("Size", "opsz", (10, 20, 100))):
        axis = AxisDescriptor()
        axis.name, axis.tag = name, tag
        axis.minimum, axis.default, axis.maximum = ends
        space.addAxis(axis)
    for width, size, wide, by in ((100, 20, 400, -80), (50, 20, 200, -40), (200, 20, 800, -200), (100, 100, 300, -20)):
        source = SourceDescriptor()
        fea = "feature kern { pos A V %d; pos [V] [A Aacute] %d; } kern;" % (by, by // 2)
        source.font, source.location = points(wide, fea), {"Width": width, "Size": size}
        space.addSource(source)
    return varLib.build(space)[0]


def save(font, name, flavor):
    font.flavor = flavor
    font.save(name)


save(points(400), "points.ttf", None)
save(TTFont("points.ttf"), "points.woff", "woff")
save(TTFont("points.ttf"), "points.woff2", "woff2")
save(strings(), "strings.woff2", "woff2")
save(ways(), "ways.woff2", "woff2")
save(glider(), "glider.woff2", "woff2")
words = "Blåbærsyltetøy, the time of the people and the government. The World is " * 9
open("words.br", "wb").write(brotli.compress(words.encode(), quality=11, mode=brotli.MODE_TEXT))


def joins():
    """`joins.woff2`: some letters of Inter, where `home`, `home_o` and `fi` are drawn as one."""
    from fontTools import subset
    from fontTools.feaLib.builder import addOpenTypeFeaturesFromString

    f = TTFont("../../../assets/fonts/inter/Inter-Regular.otf")
    how = subset.Options()
    how.layout_features, how.hinting, how.glyph_names = [], False, True
    only = subset.Subsetter(how)
    only.populate(text="aefhimnouW_ ")
    only.subset(f)
    for table in ("GSUB", "GPOS", "GDEF"):
        if table in f:
            del f[table]
    addOpenTypeFeaturesFromString(
        f,
        "languagesystem DFLT dflt; lookup A { sub h o m e by W; sub h o m e underscore o by a;"
        " sub f i by m; } A; feature liga { lookup A; } liga;",
    )
    f.flavor = "woff2"
    f.save("joins.woff2")


joins()
