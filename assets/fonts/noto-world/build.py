#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Gathers the fonts for all the languages the system's own letters do not cover.

They are Noto fonts from the npm packages `@fontsource-variable/noto-*` and
`@fontsource/noto-*`, each already cut into small files. Run on the host with `fonttools`
and `brotli`: build.py <folder with the unpacked packages>
The files are copied as they are; `world.rs` in zelqa-browser says which letters each has.
"""
import re
import shutil
import sys
from pathlib import Path

from fontTools.ttLib import TTFont

SCRIPTS = """sans sans-sc sans-kr sans-jp sans-arabic sans-hebrew sans-thai sans-devanagari sans-armenian sans-georgian
sans-bengali sans-tamil sans-telugu sans-kannada sans-malayalam sans-gujarati sans-gurmukhi
sans-sinhala sans-khmer sans-lao sans-myanmar sans-ethiopic sans-oriya sans-thaana
sans-cherokee sans-canadian-aboriginal sans-syriac sans-tifinagh sans-nko sans-mongolian
sans-javanese serif-tibetan sans-math sans-symbols
sans-symbols-2""".split()

here = Path(__file__).parent
packages = Path(sys.argv[1])
owner = {}
kept = []
for old in here.glob("*.woff2"):
    old.unlink()
for script in SCRIPTS:
    folder = packages / f"noto-{script}" / "package" / "files"
    found = sorted(folder.glob("*wght-normal*.woff2")) or sorted(folder.glob("*400-normal*.woff2"))
    if not found:
        sys.exit(f"nothing for {script}")
    for file in found:
        letters = {c for c in TTFont(file).getBestCmap() if c > 0xFF}
        # Those pages use as they please, and those that are drawn in colour.
        letters = {c for c in letters if not (0xE000 <= c <= 0xF8FF or 0x1F000 <= c <= 0x1FAFF or c >= 0xF0000)}
        new = {c for c in letters if c not in owner}
        if len(new) < 8:
            continue
        name = re.sub(r"^noto-|-wght-normal|-400-normal", "", file.stem).replace("sans-", "") + ".woff2"
        for c in new:
            owner[c] = len(kept)
        kept.append(name)
        shutil.copy(file, here / name)
ranges = []
for c in sorted(owner):
    if ranges and ranges[-1][1] == c - 1 and ranges[-1][2] == owner[c]:
        ranges[-1][1] = c
    else:
        ranges.append([c, c, owner[c]])
out = """// SPDX-License-Identifier: Apache-2.0
//! Which file has which letters, of the fonts for all languages. Made by
//! `assets/fonts/noto-world/build.py`.

/// The files, by their numbers below.
pub const FILES: [&str; %d] = [%s];

/// From one letter to another, and the file that has them all.
pub static LETTERS: [(u32, u32, u16); %d] = [%s];
""" % (
    len(kept),
    ", ".join(f'"{n}"' for n in kept),
    len(ranges),
    ", ".join(f"({a:#x}, {b:#x}, {f})" for a, b, f in ranges),
)
(here / "../../../crates/zelqa-browser/src/web/world.rs").write_text(out)
size = sum((here / n).stat().st_size for n in kept)
print(len(kept), "files", size, "bytes", len(owner), "letters", len(ranges), "ranges")
