#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Builds first-party baseline JPEG fixtures and their PPM reference images.

Uses only the Python standard library (math). The encoder is written from the
JPEG specification (ISO/IEC 10918-1): 8x8 FDCT, quantisation, zigzag order,
DC/AC Huffman coding with canonical fixed-length tables built from the
symbols that occur (so no all-ones code is ever used), byte stuffing, optional
restart intervals and 4:4:4, 4:2:0 or grayscale component layouts.

Three fixtures are written next to this script:
  zelqa-demo.jpg  64x48 YCbCr 4:2:0 colour gradient with flat patches
  zelqa-gray.jpg  37x23 grayscale (partial edge MCUs) with DRI = 2
  zelqa-full.jpg  32x24 YCbCr 4:4:4 colour bars
Each gets a matching .ppm (P6) reference produced from the same source
pixels, so the decoder tests can compare against an independent copy.
"""
import math
from pathlib import Path

ZIGZAG = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5,
    12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28,
    35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51,
    58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
]
NATURAL_TO_ZIGZAG = [0] * 64
for _z, _n in enumerate(ZIGZAG):
    NATURAL_TO_ZIGZAG[_n] = _z

COS = [
    [math.cos((2 * x + 1) * u * math.pi / 16.0) for x in range(8)]
    for u in range(8)
]


def cosine_scale(u):
    return 1.0 / math.sqrt(2.0) if u == 0 else 1.0


def fdct(block):
    tmp = [[0.0] * 8 for _ in range(8)]
    for y in range(8):
        for u in range(8):
            tmp[y][u] = cosine_scale(u) * sum(block[y][x] * COS[u][x] for x in range(8)) / 2.0
    out = [[0.0] * 8 for _ in range(8)]
    for v in range(8):
        for u in range(8):
            out[v][u] = cosine_scale(v) * sum(tmp[y][u] * COS[v][y] for y in range(8)) / 2.0
    return out


def quantize(coeffs, q):
    z = [0] * 64
    for row in range(8):
        for col in range(8):
            value = coeffs[row][col] / q[row][col]
            z[NATURAL_TO_ZIGZAG[row * 8 + col]] = int(round(value))
    return z


def bitlen(value):
    return abs(value).bit_length()


def magnitude_bits(value):
    s = bitlen(value)
    if value >= 0:
        return value, s
    return value + (1 << s) - 1, s


def build_codes(tables):
    codes = {}
    for table_id, symbols in tables.items():
        ordered = sorted(symbols)
        length = max(1, len(ordered).bit_length())
        assert len(ordered) < (1 << length), "table would need an all-ones code"
        codes[table_id] = {sym: (index, length) for index, sym in enumerate(ordered)}
    return codes


def serialise(events, codes):
    out = bytearray()
    acc = 0
    nbits = 0

    def emit(value, count):
        nonlocal acc, nbits
        acc = (acc << count) | (value & ((1 << count) - 1))
        nbits += count
        while nbits >= 8:
            nbits -= 8
            byte = (acc >> nbits) & 0xFF
            out.append(byte)
            if byte == 0xFF:
                out.append(0x00)
        acc &= (1 << nbits) - 1

    for event in events:
        if event[0] == "sym":
            code, length = codes[event[1]][event[2]]
            emit(code, length)
        else:
            emit(event[1], event[2])
    if nbits:
        emit((1 << (8 - nbits)) - 1, 8 - nbits)
    return bytes(out)


def marker(code, body):
    return b"\xff" + bytes([code]) + (len(body) + 2).to_bytes(2, "big") + body


def dqt_segment(table_id, q_natural):
    body = bytearray([table_id])
    for natural in ZIGZAG:
        body.append(q_natural[natural // 8][natural % 8])
    return marker(0xDB, bytes(body))


def dht_segment(class_id, table_id, length, symbols):
    bits = [0] * 16
    bits[length - 1] = len(symbols)
    body = bytes([(class_id << 4) | table_id]) + bytes(bits) + bytes(symbols)
    return marker(0xC4, body)


def sample_planes(rgb, w, h, subsample):
    if subsample == "gray":
        y = [
            [int(round(0.299 * rgb(i, j)[0] + 0.587 * rgb(i, j)[1] + 0.114 * rgb(i, j)[2]))
             for i in range(w)]
            for j in range(h)
        ]
        return [y]
    Y, Cb, Cr = [], [], []
    for j in range(h):
        ry, rcb, rcr = [], [], []
        for i in range(w):
            r, g, b = rgb(i, j)
            ry.append(int(round(0.299 * r + 0.587 * g + 0.114 * b)))
            rcb.append(int(round(-0.168736 * r - 0.331264 * g + 0.5 * b + 128)))
            rcr.append(int(round(0.5 * r - 0.418688 * g - 0.081312 * b + 128)))
        Y.append(ry)
        Cb.append(rcb)
        Cr.append(rcr)
    if subsample == "444":
        return [Y, Cb, Cr]

    def downsample(plane):
        out = []
        for j in range(0, h, 2):
            row = []
            for i in range(0, w, 2):
                total = 0
                for dy in (0, 1):
                    for dx in (0, 1):
                        total += plane[min(j + dy, h - 1)][min(i + dx, w - 1)]
                row.append(int(round(total / 4.0)))
            out.append(row)
        return out

    return [Y, downsample(Cb), downsample(Cr)]


def block_at(plane, bx, by, pw, ph):
    out = []
    for y in range(8):
        sy = min(by * 8 + y, ph - 1)
        row = []
        for x in range(8):
            sx = min(bx * 8 + x, pw - 1)
            row.append(plane[sy][sx] - 128)
        out.append(row)
    return out


def encode_jpeg(rgb, w, h, subsample, luma_q, chroma_q, restart_interval=None):
    planes = sample_planes(rgb, w, h, subsample)
    gray = subsample == "gray"
    if gray:
        comps = [(1, 1, 1, 0)]
        max_h = max_v = 1
    else:
        comps = [(1, 2, 2, 0), (2, 1, 1, 1), (3, 1, 1, 1)] if subsample == "420" else [
            (1, 1, 1, 0), (2, 1, 1, 1), (3, 1, 1, 1)]
        max_h = max(c[1] for c in comps)
        max_v = max(c[2] for c in comps)
    mcu_w, mcu_h = 8 * max_h, 8 * max_v
    mcus_x = (w + mcu_w - 1) // mcu_w
    mcus_y = (h + mcu_h - 1) // mcu_h
    q_by_id = {0: luma_q}
    if not gray:
        q_by_id[1] = chroma_q

    # First pass: collect per-MCU symbol events and the symbol sets. DC
    # predictors reset at every restart boundary.
    per_mcu = []
    tables = {}
    prev_dc = [0, 0, 0]
    since_rst = 0
    for my in range(mcus_y):
        for mx in range(mcus_x):
            if restart_interval and since_rst == restart_interval:
                prev_dc = [0, 0, 0]
                since_rst = 0
            since_rst += 1
            events = []
            for comp_index, (_cid, ch, cv, tq) in enumerate(comps):
                plane = planes[comp_index]
                ph, pw = len(plane), len(plane[0])
                table = 0 if comp_index == 0 else 1
                for v in range(cv):
                    for hh in range(ch):
                        bx, by = mx * ch + hh, my * cv + v
                        z = quantize(fdct(block_at(plane, bx, by, pw, ph)), q_by_id[tq])
                        diff = z[0] - prev_dc[comp_index]
                        prev_dc[comp_index] = z[0]
                        s = bitlen(diff)
                        events.append(("sym", table * 2, s))
                        value, count = magnitude_bits(diff)
                        if count:
                            events.append(("bits", value, count))
                        run = 0
                        last_nonzero = 0
                        for k in range(1, 64):
                            if z[k] == 0:
                                run += 1
                                continue
                            while run >= 16:
                                events.append(("sym", table * 2 + 1, 0xF0))
                                run -= 16
                            s = bitlen(z[k])
                            assert 1 <= s <= 10, f"AC category {s}"
                            events.append(("sym", table * 2 + 1, (run << 4) | s))
                            value, count = magnitude_bits(z[k])
                            events.append(("bits", value, count))
                            run = 0
                            last_nonzero = k
                        if last_nonzero != 63:
                            events.append(("sym", table * 2 + 1, 0x00))
            per_mcu.append(events)
            for event in events:
                if event[0] == "sym":
                    tables.setdefault(event[1], set()).add(event[2])
    codes = build_codes(tables)

    out = bytearray(b"\xff\xd8")
    out += dqt_segment(0, luma_q)
    if not gray:
        out += dqt_segment(1, chroma_q)
    sof = bytearray([8]) + h.to_bytes(2, "big") + w.to_bytes(2, "big") + bytes([len(comps)])
    for cid, ch, cv, tq in comps:
        sof += bytes([cid, (ch << 4) | cv, tq])
    out += marker(0xC0, bytes(sof))
    for table_id in sorted(tables):
        cls = 0 if table_id % 2 == 0 else 1
        ordered = sorted(tables[table_id])
        length = max(1, len(ordered).bit_length())
        out += dht_segment(cls, table_id // 2, length, ordered)
    if restart_interval:
        out += marker(0xDD, restart_interval.to_bytes(2, "big"))
    sos = bytearray([len(comps)])
    for comp_index, (cid, _ch, _cv, _tq) in enumerate(comps):
        sel = 0 if comp_index == 0 else 1
        sos += bytes([cid, (sel << 4) | sel])
    sos += bytes([0, 63, 0])
    out += marker(0xDA, bytes(sos))

    interval = restart_interval or len(per_mcu)
    rst_index = 0
    start = 0
    while start < len(per_mcu):
        stop = min(start + interval, len(per_mcu))
        events = []
        for chunk in per_mcu[start:stop]:
            events.extend(chunk)
        out += serialise(events, codes)
        start = stop
        if start < len(per_mcu) and restart_interval:
            out += b"\xff" + bytes([0xD0 + (rst_index & 7)])
            rst_index += 1
    out += b"\xff\xd9"
    return bytes(out)


def write_ppm(path, rgb, w, h):
    data = bytearray(f"P6\n{w} {h}\n255\n".encode())
    for y in range(h):
        for x in range(w):
            data += bytes(rgb(x, y))
    path.write_bytes(bytes(data))


def demo_pixel(x, y):
    if 16 <= x < 32 and 12 <= y < 28:
        return (245, 245, 245)
    if 40 <= x < 56 and 28 <= y < 44:
        return (16, 16, 16)
    if y >= 40 and x < 20:
        return (220, 40, 30)
    if y < 8 and x >= 44:
        return (30, 160, 60)
    return ((x * 255) // 63, (y * 255) // 47, ((x + y) * 255) // 110)


def gray_pixel(x, y):
    if 20 <= x < 30 and 4 <= y < 14:
        v = 250
    elif 4 <= x < 12 and 12 <= y < 20:
        v = 12
    else:
        v = (x * 6 + y * 5) % 256
    return (v, v, v)


def full_pixel(x, y):
    bar = min((x * 5) // 32, 4)
    ramp = (x * 255) // 31
    bars = [
        (ramp, 30, 40),
        (ramp, ramp, 40),
        (40, ramp, ramp),
        (ramp, 200, ramp),
        (180, 180, ramp),
    ]
    r, g, b = bars[bar]
    if y >= 12:
        r, g, b = b, r, g
    return (r, g, b)


def main():
    here = Path(__file__).parent
    luma_q = [[4] * 8 for _ in range(8)]
    chroma_q = [[8] * 8 for _ in range(8)]
    gray_q = [[2] * 8 for _ in range(8)]

    demo = encode_jpeg(demo_pixel, 64, 48, "420", luma_q, chroma_q)
    (here / "zelqa-demo.jpg").write_bytes(demo)
    write_ppm(here / "zelqa-demo.ppm", demo_pixel, 64, 48)

    gray = encode_jpeg(gray_pixel, 37, 23, "gray", gray_q, gray_q, restart_interval=2)
    (here / "zelqa-gray.jpg").write_bytes(gray)
    write_ppm(here / "zelqa-gray.ppm", gray_pixel, 37, 23)

    full = encode_jpeg(full_pixel, 32, 24, "444", luma_q, chroma_q)
    (here / "zelqa-full.jpg").write_bytes(full)
    write_ppm(here / "zelqa-full.ppm", full_pixel, 32, 24)

    for name in ("zelqa-demo", "zelqa-gray", "zelqa-full"):
        jpg = (here / f"{name}.jpg").read_bytes()
        ppm = (here / f"{name}.ppm").read_bytes()
        print(f"{name}: jpg {len(jpg)} bytes, ppm {len(ppm)} bytes")


if __name__ == "__main__":
    main()
