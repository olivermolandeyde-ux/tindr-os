# SPDX-License-Identifier: Apache-2.0
"""Packs what `gen.cjs` and `zones.py` made, each language by itself, so that a page reads
only those it asks for. Run: python3 pack.py words.txt zones.txt OUT"""
import brotli, sys
raw = open(sys.argv[1], "rb").read(); cut = raw.index(b"\n\n"); at = cut + 2; index, out = [], b""
def put(key, data):
    global out
    b = brotli.compress(data, quality=11, lgwin=18); index.append(f"{key} {len(data)} {len(b)}"); out += b
for line in raw[:cut].decode().split("\n"):
    key, n = line.rsplit(" ", 1); put(key, raw[at:at + int(n)]); at += int(n)
put("#", open(sys.argv[2], "rb").read())
open(sys.argv[3], "wb").write(("\n".join(index) + "\n\n").encode() + out)
print(len(index), len(out))
