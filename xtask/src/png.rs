// SPDX-License-Identifier: Apache-2.0
//! Tindr's own minimal PNG writer and reader for screenshots and golden images.
//!
//! Writer: 8-bit RGB, no interlace, filter 0, zlib stream with fixed-Huffman deflate blocks and a
//! greedy LZ77 matcher (screens are mostly flat colour, which compresses well).
//! Reader: accepts exactly what the writer produces, which is all golden images need because
//! Tindr writes them itself (decision D6). Explicit limits, each rejected with a clear error:
//! - colour type 2 (8-bit RGB) only: no palette, grey or alpha, no 16-bit, no interlace;
//! - row filter 0 only;
//! - deflate stored and fixed-Huffman blocks only (no dynamic Huffman, which most other encoders
//!   use), so PNGs from other tools are refused with [`FOREIGN_PNG`] in the message;
//! - at most 16384 x 16384 pixels, and inflated data may not exceed the size IHDR implies.
//!
//! A full PNG decoder for the OS itself is planned for M10.

use crate::ppm::Image;
use tindr_efi::crc32::crc32;

/// Appears in every error for a valid PNG that uses features outside Tindr's own subset.
pub const FOREIGN_PNG: &str = "not a Tindr-written PNG";

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

#[derive(Default)]
struct BitWriter {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl BitWriter {
    fn bits(&mut self, value: u32, count: u32) {
        self.acc |= value << self.n;
        self.n += count;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    /// Huffman codes are defined MSB-first; deflate packs bits LSB-first.
    fn code(&mut self, code: u32, len: u32) {
        let rev = code.reverse_bits() >> (32 - len);
        self.bits(rev, len);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

fn lit_len_code(w: &mut BitWriter, sym: u32) {
    match sym {
        0..=143 => w.code(0x30 + sym, 8),
        144..=255 => w.code(0x190 + sym - 144, 9),
        256..=279 => w.code(sym - 256, 7),
        _ => w.code(0xC0 + sym - 280, 8),
    }
}

fn emit_match(w: &mut BitWriter, len: usize, dist: usize) {
    let li = LEN_BASE
        .iter()
        .rposition(|&b| usize::from(b) <= len)
        .unwrap_or(0);
    lit_len_code(w, 257 + li as u32);
    w.bits(
        (len - usize::from(LEN_BASE[li])) as u32,
        u32::from(LEN_EXTRA[li]),
    );
    let di = DIST_BASE
        .iter()
        .rposition(|&b| usize::from(b) <= dist)
        .unwrap_or(0);
    w.code(di as u32, 5);
    w.bits(
        (dist - usize::from(DIST_BASE[di])) as u32,
        u32::from(DIST_EXTRA[di]),
    );
}

/// Raw deflate, a single final fixed-Huffman block.
pub fn deflate(data: &[u8]) -> Vec<u8> {
    const WINDOW: usize = 32768;
    const HASH_BITS: u32 = 15;
    let mut head = vec![usize::MAX; 1 << HASH_BITS];
    let hash = |i: usize| -> usize {
        let v = u32::from(data[i]) | u32::from(data[i + 1]) << 8 | u32::from(data[i + 2]) << 16;
        (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };
    let mut w = BitWriter::default();
    w.bits(1, 1); // BFINAL
    w.bits(1, 2); // BTYPE = fixed Huffman
    let mut i = 0;
    while i < data.len() {
        let mut best = (0usize, 0usize);
        if i + 3 <= data.len() {
            let h = hash(i);
            // Distance-1 runs (flat colour) and the hashed candidate.
            for cand in [i.wrapping_sub(3), head[h]] {
                if cand < i && i - cand <= WINDOW {
                    let max = (data.len() - i).min(258);
                    let mut l = 0;
                    while l < max && data[cand + l] == data[i + l] {
                        l += 1;
                    }
                    if l > best.0 {
                        best = (l, i - cand);
                    }
                }
            }
            head[h] = i;
        }
        if best.0 >= 3 {
            emit_match(&mut w, best.0, best.1);
            for k in i + 1..(i + best.0).min(data.len().saturating_sub(2)) {
                head[hash(k)] = k;
            }
            i += best.0;
        } else {
            lit_len_code(&mut w, u32::from(data[i]));
            i += 1;
        }
    }
    lit_len_code(&mut w, 256);
    w.finish()
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
}

impl BitReader<'_> {
    fn bit(&mut self) -> Result<u32, String> {
        let byte = *self.data.get(self.pos).ok_or("deflate stream truncated")?;
        let b = (u32::from(byte) >> self.bit) & 1;
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.pos += 1;
        }
        Ok(b)
    }

    fn bits(&mut self, n: u32) -> Result<u32, String> {
        let mut v = 0;
        for i in 0..n {
            v |= self.bit()? << i;
        }
        Ok(v)
    }

    fn huff(&mut self, n: u32) -> Result<u32, String> {
        let mut v = 0;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Ok(v)
    }

    fn fixed_symbol(&mut self) -> Result<u32, String> {
        let mut v = self.huff(7)?;
        if v <= 0x17 {
            return Ok(256 + v);
        }
        v = (v << 1) | self.bit()?;
        if (0x30..=0xBF).contains(&v) {
            return Ok(v - 0x30);
        }
        if (0xC0..=0xC7).contains(&v) {
            return Ok(280 + v - 0xC0);
        }
        v = (v << 1) | self.bit()?;
        if (0x190..=0x1FF).contains(&v) {
            return Ok(144 + v - 0x190);
        }
        Err("invalid fixed Huffman code".into())
    }
}

/// Raw inflate supporting stored and fixed-Huffman blocks. `limit` caps the output size.
pub fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut r = BitReader {
        data,
        pos: 0,
        bit: 0,
    };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = r.bits(1)?;
        match r.bits(2)? {
            0 => {
                if r.bit != 0 {
                    r.bit = 0;
                    r.pos += 1;
                }
                let hdr = data
                    .get(r.pos..r.pos + 4)
                    .ok_or("stored block header truncated")?;
                let len = usize::from(u16::from_le_bytes([hdr[0], hdr[1]]));
                if u16::from_le_bytes([hdr[0], hdr[1]]) != !u16::from_le_bytes([hdr[2], hdr[3]]) {
                    return Err("stored block length check failed".into());
                }
                r.pos += 4;
                let body = data
                    .get(r.pos..r.pos + len)
                    .ok_or("stored block truncated")?;
                out.extend_from_slice(body);
                r.pos += len;
            }
            1 => loop {
                let sym = r.fixed_symbol()?;
                match sym {
                    0..=255 => out.push(sym as u8),
                    256 => break,
                    257..=285 => {
                        let li = (sym - 257) as usize;
                        let len =
                            usize::from(LEN_BASE[li]) + r.bits(u32::from(LEN_EXTRA[li]))? as usize;
                        let di = r.huff(5)? as usize;
                        if di >= 30 {
                            return Err("invalid distance code".into());
                        }
                        let dist = usize::from(DIST_BASE[di])
                            + r.bits(u32::from(DIST_EXTRA[di]))? as usize;
                        if dist > out.len() {
                            return Err("distance points before start of output".into());
                        }
                        for _ in 0..len {
                            out.push(out[out.len() - dist]);
                        }
                    }
                    _ => return Err("invalid length symbol".into()),
                }
                if out.len() > limit {
                    return Err("inflated data exceeds limit".into());
                }
            },
            2 => {
                return Err(format!(
                    "{FOREIGN_PNG}: uses dynamic Huffman deflate blocks (only stored/fixed are read)"
                ));
            }
            _ => return Err("invalid deflate block type 3".into()),
        }
        if out.len() > limit {
            return Err("inflated data exceeds limit".into());
        }
        if last == 1 {
            return Ok(out);
        }
    }
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += u32::from(x);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

pub fn encode(img: &Image) -> Vec<u8> {
    let stride = img.width * 3;
    let mut raw = Vec::with_capacity((stride + 1) * img.height);
    for row in img.rgb.chunks_exact(stride) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    z.extend_from_slice(&deflate(&raw));
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(img.width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(img.height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = SIGNATURE.to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

pub fn decode(data: &[u8]) -> Result<Image, String> {
    if data.get(..8) != Some(&SIGNATURE[..]) {
        return Err("not a PNG".into());
    }
    let mut pos = 8;
    let (mut w, mut h) = (0usize, 0usize);
    let mut z = Vec::new();
    loop {
        let len_bytes = data.get(pos..pos + 4).ok_or("PNG truncated")?;
        let len =
            u32::from_be_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]]) as usize;
        let body = data
            .get(pos + 4..pos + 8 + len)
            .ok_or("PNG chunk truncated")?;
        let crc = data
            .get(pos + 8 + len..pos + 12 + len)
            .ok_or("PNG CRC truncated")?;
        if crc32(body).to_be_bytes() != crc {
            return Err("PNG chunk CRC mismatch".into());
        }
        let (kind, payload) = body.split_at(4);
        match kind {
            b"IHDR" => {
                if payload.len() != 13 || payload[8..] != [8, 2, 0, 0, 0] {
                    return Err(format!(
                        "{FOREIGN_PNG}: format bit depth {} colour type {} interlace {} \
                         (only 8-bit RGB, colour type 2, no interlace)",
                        payload.get(8).copied().unwrap_or(0),
                        payload.get(9).copied().unwrap_or(0),
                        payload.get(12).copied().unwrap_or(0)
                    ));
                }
                w = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
                h = u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]) as usize;
                if w == 0 || h == 0 || w > 16384 || h > 16384 {
                    return Err("unreasonable PNG size".into());
                }
            }
            b"IDAT" => z.extend_from_slice(payload),
            b"IEND" => break,
            _ => {}
        }
        pos += 12 + len;
    }
    if w == 0 || z.len() < 6 || z[0] & 0x0F != 8 {
        return Err("missing IHDR or bad zlib header".into());
    }
    let stride = w * 3;
    let raw = inflate(&z[2..z.len() - 4], (stride + 1) * h)?;
    let adler = &z[z.len() - 4..];
    if adler32(&raw).to_be_bytes() != adler {
        return Err("zlib Adler-32 mismatch".into());
    }
    if raw.len() != (stride + 1) * h {
        return Err("PNG pixel data has the wrong size".into());
    }
    let mut rgb = Vec::with_capacity(stride * h);
    for row in raw.chunks_exact(stride + 1) {
        if row[0] != 0 {
            return Err(format!(
                "{FOREIGN_PNG}: row filter {} (only filter 0)",
                row[0]
            ));
        }
        rgb.extend_from_slice(&row[1..]);
    }
    Ok(Image {
        width: w,
        height: h,
        rgb,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deflate_round_trip_various_inputs() {
        let mut x: u64 = 0x5eed;
        let mut rnd = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let inputs: Vec<Vec<u8>> = vec![
            vec![],
            b"a".to_vec(),
            vec![7; 100_000],
            (0..70_000).map(|i| (i % 251) as u8).collect(),
            (0..20_000).map(|_| rnd() as u8).collect(),
            (0..50_000)
                .map(|i| {
                    if (i / 1000) % 2 == 0 {
                        0x20
                    } else {
                        rnd() as u8 & 3
                    }
                })
                .collect(),
        ];
        for d in inputs {
            let c = deflate(&d);
            assert_eq!(inflate(&c, d.len()).unwrap(), d);
        }
        assert!(deflate(&[0; 100_000]).len() < 1000);
    }

    #[test]
    fn known_stored_block_and_adler() {
        // A stored block produced by hand: BFINAL=1, BTYPE=00, LEN=3, NLEN=!3, "abc".
        let s = [0x01, 0x03, 0x00, 0xFC, 0xFF, b'a', b'b', b'c'];
        assert_eq!(inflate(&s, 10).unwrap(), b"abc");
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn png_round_trip_and_corruption() {
        let img = Image {
            width: 64,
            height: 40,
            rgb: (0..64 * 40 * 3)
                .map(|i| if i % 97 < 50 { 0x10 } else { (i % 256) as u8 })
                .collect(),
        };
        let png = encode(&img);
        assert_eq!(decode(&png).unwrap(), img);
        let mut bad = png.clone();
        let mid = bad.len() / 2;
        bad[mid] ^= 0x40;
        assert!(decode(&bad).is_err());
        assert!(decode(&png[..png.len() - 5]).is_err());
    }

    /// PNGs written by other software (Pillow fixtures in xtask/testdata) are refused with a
    /// clear message instead of being misread.
    #[test]
    fn foreign_pngs_are_rejected_clearly() {
        let rgb = include_bytes!("../testdata/foreign-rgb.png");
        let e = decode(rgb).unwrap_err();
        assert!(
            e.contains(FOREIGN_PNG) && e.contains("dynamic Huffman"),
            "{e}"
        );
        let rgba = include_bytes!("../testdata/foreign-rgba.png");
        let e = decode(rgba).unwrap_err();
        assert!(
            e.contains(FOREIGN_PNG) && e.contains("colour type 6"),
            "{e}"
        );
    }

    #[test]
    fn subset_limits_are_enforced() {
        let img = Image {
            width: 4,
            height: 2,
            rgb: vec![7; 24],
        };
        // Row filter 1 (Sub) in an otherwise valid Tindr PNG.
        let mut raw = Vec::new();
        for row in img.rgb.as_chunks::<12>().0 {
            raw.push(1);
            raw.extend_from_slice(row);
        }
        let mut z = vec![0x78, 0x01];
        z.extend_from_slice(&deflate(&raw));
        z.extend_from_slice(&adler32(&raw).to_be_bytes());
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&4u32.to_be_bytes());
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        let build = |ihdr: &[u8], z: &[u8]| {
            let mut out = SIGNATURE.to_vec();
            chunk(&mut out, b"IHDR", ihdr);
            chunk(&mut out, b"IDAT", z);
            chunk(&mut out, b"IEND", &[]);
            out
        };
        let e = decode(&build(&ihdr, &z)).unwrap_err();
        assert!(e.contains("row filter 1"), "{e}");
        // Interlaced and 16-bit variants of a valid header.
        let mut inter = ihdr.clone();
        inter[12] = 1;
        assert!(
            decode(&build(&inter, &z))
                .unwrap_err()
                .contains("interlace 1")
        );
        let mut deep = ihdr.clone();
        deep[8] = 16;
        assert!(
            decode(&build(&deep, &z))
                .unwrap_err()
                .contains("bit depth 16")
        );
        // Oversized dimensions.
        let mut huge = ihdr.clone();
        huge[0..4].copy_from_slice(&20000u32.to_be_bytes());
        assert!(
            decode(&build(&huge, &z))
                .unwrap_err()
                .contains("unreasonable")
        );
        // More inflated data than IHDR allows.
        let mut small = ihdr;
        small[4..8].copy_from_slice(&1u32.to_be_bytes());
        assert!(
            decode(&build(&small, &z))
                .unwrap_err()
                .contains("exceeds limit")
        );
    }

    #[test]
    fn fuzz_inflate_never_panics() {
        let mut x: u64 = 0xfeed_face;
        for _ in 0..3000 {
            let d: Vec<u8> = (0..(x % 64))
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x as u8
                })
                .collect();
            let _ = inflate(&d, 1 << 16);
            let _ = decode(&d);
        }
    }
}
