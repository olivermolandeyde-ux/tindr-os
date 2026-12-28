#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Writes `old.bin`: which letter each byte, or pair of bytes, is in the encodings that
older pages are written in (https://encoding.spec.whatwg.org). Run on the host: build.py

First 128 letters for each of ONE, for the bytes from 0x80 on; then for each of TWO, 94*256
or 126*256 letters for a first byte from 0x81 on and any second. Each is two bytes, the low
one first, and 0 where there is none.
"""
import struct
from pathlib import Path

ONE = """cp866 iso8859_2 iso8859_3 iso8859_4 iso8859_5 iso8859_6 iso8859_7 iso8859_8 iso8859_10
iso8859_13 iso8859_14 iso8859_15 iso8859_16 koi8_r koi8_u mac_roman cp874 cp1250 cp1251 cp1252 cp1253
cp1254 cp1255 cp1256 cp1257 cp1258 mac_cyrillic""".split()
TWO = "cp932 gb18030 big5hkscs cp949 euc_jp".split()


def letter(data, name):
    try:
        text = data.decode(name)
    except UnicodeDecodeError:
        # Those with no letter in the old set are kept as the byte itself, as others do.
        return data[0] if len(data) == 1 and name.startswith("cp125") else 0
    return ord(text) if len(text) == 1 and ord(text) < 0x10000 else 0


out = []
for name in ONE:
    out += [letter(bytes([b]), name) for b in range(0x80, 0x100)]
for name in TWO:
    for lead in range(0x81, 0xFF):
        out += [letter(bytes([lead, trail]), name) for trail in range(256)]
# The rare letters of EUC-JP, which stand after a byte of 0x8f.
for lead in range(0x81, 0xFF):
    out += [letter(bytes([0x8F, lead, trail]), "euc_jp") for trail in range(256)]
data = struct.pack(f"<{len(out)}H", *out)
(Path(__file__).parent / "old.bin").write_bytes(data)
print(len(data), "bytes")
