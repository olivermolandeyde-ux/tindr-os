# SPDX-License-Identifier: Apache-2.0
"""Makes `zones.txt` from the time zone files (public domain, IANA) on the host: a line for
each zone with what it is ahead by at first, each change since (seconds from the last, and what
it is ahead by then, in base 36), and the rule after the last. Run: python3 zones.py OUT"""
import os, struct, sys
ROOT = "/usr/share/zoneinfo"
def b36(n):
    s, m = "", abs(n)
    while True:
        s = "0123456789abcdefghijklmnopqrstuvwxyz"[m % 36] + s; m //= 36
        if not m: return ("-" if n < 0 else "") + s
lines, by = [], {}
for d, _, files in sorted(os.walk(ROOT)):
    rel = os.path.relpath(d, ROOT)
    if rel.startswith(("posix", "right")): continue
    for f in sorted(files):
        name = f if rel == "." else f"{rel}/{f}"
        raw = open(os.path.join(d, f), "rb").read()
        if raw[:4] != b"TZif" or name in ("localtime", "posixrules", "Factory"): continue
        def head(at): return struct.unpack(">6I", raw[at + 20:at + 44])
        g, s, l, t, ty, c = head(0); at = 44 + t * 5 + ty * 6 + c + l * 8 + s + g
        g, s, l, t, ty, c = head(at); at += 44
        times = struct.unpack(f">{t}q", raw[at:at + 8 * t]); kinds = raw[at + 8 * t:at + 9 * t]; at += 9 * t
        offs = [struct.unpack(">i", raw[at + 6 * n:at + 6 * n + 4])[0] for n in range(ty)]
        foot = raw.rindex(b"\n", 0, len(raw) - 1); rule = raw[foot + 1:-1].decode()
        out, last, off = [], 0, offs[0]; first = off
        for when, k in zip(times, kinds):
            if when < -2**33: first = off = offs[k]; continue
            if offs[k] != off: out.append(f"{b36(when - last)}:{b36(offs[k])}"); last, off = when, offs[k]
        body = f"{b36(first)}|{' '.join(out)}|{rule}"
        if body in by and len(out) > 3: lines.append(f"{name}={by[body]}")
        else: by[body] = name; lines.append(f"{name}|{body}")
# Older names that this host has no files for.
have = {l.split('|')[0].split('=')[0]: l for l in lines}
for l in open(f"{ROOT}/tzdata.zi"):
    if l.startswith("L "):
        _, to, name = l.split()
        if name not in have and to in have: lines.append(f"{name}={have[to].split('=')[1] if '=' in have[to].split('|')[0] else to}")
open(sys.argv[1], "w").write("\n" + "\n".join(lines) + "\n")
print(len(lines), os.path.getsize(sys.argv[1]))
