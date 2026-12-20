#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Builds the first-party 48 kHz 16-bit stereo WAV demo played by the audio test.

Uses only the Python standard library (math + struct). The file is 0.5 s long:
the first quarter is a 440 Hz tone at amplitude 8000 and the second quarter is
a 660 Hz tone at amplitude 6000, both on the left and right channels. Every
field in the canonical 44-byte RIFF/WAVE header is written explicitly.
"""
import math
import struct
from pathlib import Path

RATE = 48000
CHANNELS = 2
BITS = 16
HALF_FRAMES = RATE // 4


def sample(index):
    if index < HALF_FRAMES:
        hz, amp = 440, 8000
        phase = index
    else:
        hz, amp = 660, 6000
        phase = index - HALF_FRAMES
    return int(round(amp * math.sin(2.0 * math.pi * hz * phase / RATE)))


def main():
    frames = RATE // 2
    data = bytearray()
    for i in range(frames):
        value = sample(i)
        data.extend(struct.pack("<hh", value, value))
    block_align = CHANNELS * BITS // 8
    byte_rate = RATE * block_align
    header = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVE"
    header += b"fmt " + struct.pack(
        "<IHHIIHH", 16, 1, CHANNELS, RATE, byte_rate, block_align, BITS
    )
    header += b"data" + struct.pack("<I", len(data))
    out = Path(__file__).with_name("zelqa-demo.wav")
    out.write_bytes(header + bytes(data))
    print(f"wrote {out} ({len(header) + len(data)} bytes, {frames} frames)")


if __name__ == "__main__":
    main()
