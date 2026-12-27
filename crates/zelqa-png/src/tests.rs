// SPDX-License-Identifier: Apache-2.0
//! Host tests for the PNG decoder: checksums, all deflate block types, all row
//! filters, every colour type and depth, Adam7, error paths and mutation fuzz.

use super::*;
use alloc::vec;
use alloc::vec::Vec;

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn png_from_chunks(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    for &(kind, payload) in chunks {
        chunk(&mut out, kind, payload);
    }
    out
}

fn stored_deflate(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if data.is_empty() {
        // One final stored block with LEN = 0 and NLEN = 0xFFFF.
        out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
        return out;
    }
    let mut blocks = data.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        let last = blocks.peek().is_none();
        out.push(if last { 1 } else { 0 });
        let len = block.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    out
}

fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    let mut z = vec![0x78, 0x01];
    z.extend_from_slice(&stored_deflate(raw));
    z.extend_from_slice(&adler32(raw).to_be_bytes());
    z
}

fn ihdr_payload(w: u32, h: u32, bd: u8, ct: u8, interlace: u8) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&w.to_be_bytes());
    p.extend_from_slice(&h.to_be_bytes());
    p.extend_from_slice(&[bd, ct, 0, 0, interlace]);
    p
}

#[allow(clippy::too_many_arguments)]
fn build_png_with_z(
    w: u32,
    h: u32,
    bd: u8,
    ct: u8,
    interlace: u8,
    plte: Option<&[u8]>,
    trns: Option<&[u8]>,
    z: &[u8],
) -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    chunk(&mut out, b"IHDR", &ihdr_payload(w, h, bd, ct, interlace));
    if let Some(p) = plte {
        chunk(&mut out, b"PLTE", p);
    }
    if let Some(t) = trns {
        chunk(&mut out, b"tRNS", t);
    }
    chunk(&mut out, b"IDAT", z);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[allow(clippy::too_many_arguments)]
fn build_png(
    w: u32,
    h: u32,
    bd: u8,
    ct: u8,
    interlace: u8,
    plte: Option<&[u8]>,
    trns: Option<&[u8]>,
    raw: &[u8],
) -> Vec<u8> {
    build_png_with_z(w, h, bd, ct, interlace, plte, trns, &zlib_stored(raw))
}

fn pack_samples(samples: &[u16], bit_depth: u8) -> Vec<u8> {
    match bit_depth {
        1 | 2 | 4 => {
            let per_byte = 8 / usize::from(bit_depth);
            let mut out = Vec::new();
            for group in samples.chunks(per_byte) {
                let mut byte = 0u8;
                for (i, &s) in group.iter().enumerate() {
                    let shift = 8 - usize::from(bit_depth) * (i + 1);
                    byte |= (s as u8) << shift;
                }
                out.push(byte);
            }
            out
        }
        8 => samples.iter().map(|&s| s as u8).collect(),
        16 => samples.iter().flat_map(|s| s.to_be_bytes()).collect(),
        _ => panic!("bad test bit depth"),
    }
}

/// Encodes unfiltered scanlines with the chosen filter per row (forward filters).
fn filtered_scanlines(rows: &[Vec<u8>], bpp: usize, filters: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        let filter = filters[y % filters.len()];
        out.push(filter);
        for (i, &x) in row.iter().enumerate() {
            let a = if i >= bpp { row[i - bpp] } else { 0 };
            let b = if y > 0 { rows[y - 1][i] } else { 0 };
            let c = if y > 0 && i >= bpp {
                rows[y - 1][i - bpp]
            } else {
                0
            };
            let pred = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => paeth(a, b, c),
                _ => panic!("bad test filter"),
            };
            out.push(x.wrapping_sub(pred));
        }
    }
    out
}

fn decode_rows(
    w: u32,
    h: u32,
    bd: u8,
    ct: u8,
    rows: &[Vec<u16>],
    plte: Option<&[u8]>,
    trns: Option<&[u8]>,
) -> Result<Image, Error> {
    let bits = channels(ct) * usize::from(bd);
    let bpp = (bits / 8).max(1);
    let packed: Vec<Vec<u8>> = rows.iter().map(|r| pack_samples(r, bd)).collect();
    let raw = filtered_scanlines(&packed, bpp, &[0]);
    decode(&build_png(w, h, bd, ct, 0, plte, trns, &raw))
}

fn idat_bytes(png: &[u8]) -> Vec<u8> {
    let mut pos = 8usize;
    let mut z = Vec::new();
    while pos + 12 <= png.len() {
        let len = be32(png, pos) as usize;
        let kind = &png[pos + 4..pos + 8];
        let payload = &png[pos + 8..pos + 8 + len];
        if kind == b"IDAT" {
            z.extend_from_slice(payload);
        }
        pos += 12 + len;
    }
    z
}

#[test]
fn checksums_match_known_vectors() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
    assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
}

#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl Bits {
    fn raw(&mut self, value: u32, count: u32) {
        self.acc |= value << self.n;
        self.n += count;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    /// Deflate writes Huffman codes MSB-first in the stream, LSB-first in bytes.
    fn code(&mut self, code: u32, len: u32) {
        let rev = code.reverse_bits() >> (32 - len);
        self.raw(rev, len);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

fn fixed_symbol(b: &mut Bits, sym: u32) {
    match sym {
        0..=143 => b.code(0x30 + sym, 8),
        144..=255 => b.code(0x190 + sym - 144, 9),
        256..=279 => b.code(sym - 256, 7),
        _ => b.code(0xC0 + sym - 280, 8),
    }
}

#[test]
fn inflate_stored_fixed_and_errors() {
    // Stored block.
    let stored = stored_deflate(b"stored block payload");
    assert_eq!(inflate(&stored, 100).unwrap(), b"stored block payload");
    assert_eq!(inflate(&stored_deflate(b""), 10).unwrap(), b"");
    assert_eq!(
        inflate(&stored_deflate(b"abcdef"), 5).unwrap_err(),
        Error::DataSize
    );

    // Fixed-Huffman block with literals only.
    let mut b = Bits::default();
    b.raw(1, 1); // BFINAL
    b.raw(1, 2); // BTYPE = fixed
    for &byte in b"fixed!" {
        fixed_symbol(&mut b, u32::from(byte));
    }
    fixed_symbol(&mut b, 256);
    assert_eq!(inflate(&b.finish(), 100).unwrap(), b"fixed!");

    // Fixed block with a length-3, distance-1 back reference.
    let mut b = Bits::default();
    b.raw(1, 1);
    b.raw(1, 2);
    fixed_symbol(&mut b, u32::from(b'a'));
    fixed_symbol(&mut b, 257);
    b.code(0, 5); // distance symbol 0 => distance 1
    fixed_symbol(&mut b, 256);
    assert_eq!(inflate(&b.finish(), 100).unwrap(), b"aaaa");

    // A distance pointing before the start of the output is rejected.
    let mut b = Bits::default();
    b.raw(1, 1);
    b.raw(1, 2);
    fixed_symbol(&mut b, u32::from(b'a'));
    fixed_symbol(&mut b, 257);
    b.code(1, 5); // distance symbol 1 => at least 2
    fixed_symbol(&mut b, 256);
    assert_eq!(inflate(&b.finish(), 100).unwrap_err(), Error::BadDeflate);

    // Bad block type 3, truncated stored block, bad stored length check.
    assert_eq!(inflate(&[0x07], 10).unwrap_err(), Error::BadDeflate);
    assert_eq!(
        inflate(&[0x01, 3, 0, 0xFC, 0xFF, b'a'], 10).unwrap_err(),
        Error::BadDeflate
    );
    assert_eq!(
        inflate(&[0x01, 3, 0, 0, 0, b'a', b'b', b'c'], 10).unwrap_err(),
        Error::BadDeflate
    );
}

#[test]
fn foreign_pngs_use_dynamic_huffman_and_filters() {
    // Generated on the build host with Pillow; both use dynamic Huffman deflate
    // blocks and row filters 1..4.
    let rgb = include_bytes!("../../../xtask/testdata/foreign-rgb.png");
    let rgba = include_bytes!("../../../xtask/testdata/foreign-rgba.png");
    for png in [&rgb[..], &rgba[..]] {
        let z = idat_bytes(png);
        assert_eq!((z[2] >> 1) & 3, 2, "fixture must use dynamic Huffman");
    }

    let img = decode(rgb).unwrap();
    assert_eq!((img.width(), img.height()), (64, 64));
    assert_eq!(img.pixel(0, 0), Some(Rgba::rgb(0, 0, 0)));
    assert_eq!(img.pixel(63, 0), Some(Rgba::rgb(252, 0, 0)));
    assert_eq!(img.pixel(0, 63), Some(Rgba::rgb(0, 252, 0)));
    assert_eq!(img.pixel(63, 63), Some(Rgba::rgb(252, 252, 129)));
    assert_eq!(img.pixel(5, 7), Some(Rgba::rgb(20, 28, 35)));
    assert_eq!(img.pixel(32, 32), Some(Rgba::rgb(128, 128, 0)));
    assert!(img.pixel(64, 0).is_none());

    let img = decode(rgba).unwrap();
    assert_eq!((img.width(), img.height()), (64, 64));
    assert_eq!(img.pixel(0, 0), Some(Rgba::rgb(0, 0, 0)));
    assert_eq!(img.pixel(63, 63), Some(Rgba::rgb(252, 252, 129)));
    assert_eq!(img.pixel(5, 7), Some(Rgba::rgb(20, 28, 35)));
    assert!(img.pixels().iter().all(|p| p.a == 255));
}

#[test]
fn all_five_row_filters_reconstruct() {
    let w = 8usize;
    let h = 5usize;
    let expected: Vec<Vec<u16>> = (0..h)
        .map(|y| {
            let mut row = Vec::new();
            for x in 0..w {
                let r = (x * 29 + y * 7) % 256;
                let g = (x * 3 + y * 53) % 256;
                let b = (x * 17 + y * 11 + 9) % 256;
                let a = (x * 11 + y * 23 + 40) % 256;
                row.extend_from_slice(&[r as u16, g as u16, b as u16, a as u16]);
            }
            row
        })
        .collect();
    let packed: Vec<Vec<u8>> = expected.iter().map(|r| pack_samples(r, 8)).collect();
    let raw = filtered_scanlines(&packed, 4, &[0, 1, 2, 3, 4]);
    let img = decode(&build_png(8, 5, 8, 6, 0, None, None, &raw)).unwrap();
    for (y, row) in expected.iter().enumerate() {
        for x in 0..w {
            let want = Rgba::new(
                row[x * 4] as u8,
                row[x * 4 + 1] as u8,
                row[x * 4 + 2] as u8,
                row[x * 4 + 3] as u8,
            );
            assert_eq!(img.pixel(x as u32, y as u32), Some(want), "pixel {x},{y}");
        }
    }

    // 16-bit RGBA uses a wider bytes-per-pixel for the filters.
    let expected16: Vec<Vec<u16>> = (0..4)
        .map(|y| {
            let mut row = Vec::new();
            for x in 0..3 {
                row.extend_from_slice(&[
                    0x1200 + x as u16 * 0x100 + y as u16,
                    0x3400 + y as u16 * 0x100,
                    0x5600 + x as u16 * 0x200,
                    0xFF00 - y as u16 * 0x100,
                ]);
            }
            row
        })
        .collect();
    let packed16: Vec<Vec<u8>> = expected16.iter().map(|r| pack_samples(r, 16)).collect();
    let raw16 = filtered_scanlines(&packed16, 8, &[4, 3, 2, 1]);
    let img = decode(&build_png(3, 4, 16, 6, 0, None, None, &raw16)).unwrap();
    for (y, row) in expected16.iter().enumerate() {
        for x in 0..3 {
            let want = Rgba::new(
                (row[x * 4] >> 8) as u8,
                (row[x * 4 + 1] >> 8) as u8,
                (row[x * 4 + 2] >> 8) as u8,
                (row[x * 4 + 3] >> 8) as u8,
            );
            assert_eq!(img.pixel(x as u32, y as u32), Some(want));
        }
    }
}

#[test]
fn colour_types_and_depths_scale_to_rgba() {
    // Grey 1/2/4/8/16.
    let img = decode_rows(
        5,
        2,
        1,
        0,
        &[vec![0, 1, 1, 0, 1], vec![1, 0, 0, 1, 0]],
        None,
        None,
    )
    .unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::rgb(0, 0, 0)));
    assert_eq!(img.pixel(1, 0), Some(Rgba::rgb(255, 255, 255)));
    assert_eq!(img.pixel(0, 1), Some(Rgba::rgb(255, 255, 255)));
    assert_eq!(img.pixel(1, 1), Some(Rgba::rgb(0, 0, 0)));

    let img = decode_rows(4, 1, 2, 0, &[vec![0, 1, 2, 3]], None, None).unwrap();
    let vals: Vec<u8> = (0..4).map(|x| img.pixel(x, 0).unwrap().r).collect();
    assert_eq!(vals, [0, 85, 170, 255]);

    let img = decode_rows(4, 1, 4, 0, &[vec![0, 1, 8, 15]], None, None).unwrap();
    let vals: Vec<u8> = (0..4).map(|x| img.pixel(x, 0).unwrap().r).collect();
    assert_eq!(vals, [0, 17, 136, 255]);

    let img = decode_rows(3, 1, 8, 0, &[vec![0, 100, 255]], None, None).unwrap();
    assert_eq!(
        img.pixels(),
        &[
            Rgba::rgb(0, 0, 0),
            Rgba::rgb(100, 100, 100),
            Rgba::rgb(255, 255, 255)
        ]
    );

    let img = decode_rows(3, 1, 16, 0, &[vec![0, 0x8000, 0xFFFF]], None, None).unwrap();
    let vals: Vec<u8> = (0..3).map(|x| img.pixel(x, 0).unwrap().r).collect();
    assert_eq!(vals, [0, 128, 255]);

    // Grey + alpha 8 and 16 bit.
    let img = decode_rows(2, 1, 8, 4, &[vec![100, 50, 200, 255]], None, None).unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::new(100, 100, 100, 50)));
    assert_eq!(img.pixel(1, 0), Some(Rgba::new(200, 200, 200, 255)));
    let img = decode_rows(1, 1, 16, 4, &[vec![0x1234, 0xABCD]], None, None).unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::new(0x12, 0x12, 0x12, 0xAB)));

    // RGB 8 and 16 bit.
    let img = decode_rows(2, 1, 8, 2, &[vec![10, 20, 30, 200, 100, 50]], None, None).unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::rgb(10, 20, 30)));
    assert_eq!(img.pixel(1, 0), Some(Rgba::rgb(200, 100, 50)));
    let img = decode_rows(1, 1, 16, 2, &[vec![0x12FF, 0x5688, 0x9ABC]], None, None).unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::rgb(0x12, 0x56, 0x9A)));

    // RGBA 8 and 16 bit.
    let img = decode_rows(1, 1, 8, 6, &[vec![1, 2, 3, 4]], None, None).unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::new(1, 2, 3, 4)));
    let img = decode_rows(
        1,
        1,
        16,
        6,
        &[vec![0x1234, 0x5678, 0x9ABC, 0xDEF0]],
        None,
        None,
    )
    .unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::new(0x12, 0x56, 0x9A, 0xDE)));
}

#[test]
fn palette_and_trns_transparency() {
    let pal = [10u8, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
    let trns = [255u8, 128, 0];
    // 1-bit palette needs a palette of at most two entries; use a 2-entry one.
    let pal2 = &pal[..6];
    let img = decode_rows(4, 1, 1, 3, &[vec![0, 1, 1, 0]], Some(pal2), None).unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::rgb(10, 20, 30)));
    assert_eq!(img.pixel(1, 0), Some(Rgba::rgb(40, 50, 60)));
    assert_eq!(img.pixel(2, 0), Some(Rgba::rgb(40, 50, 60)));
    assert_eq!(img.pixel(3, 0), Some(Rgba::rgb(10, 20, 30)));

    for bd in [2u8, 4, 8] {
        let img = decode_rows(4, 1, bd, 3, &[vec![0, 1, 2, 3]], Some(&pal), Some(&trns)).unwrap();
        assert_eq!(img.pixel(0, 0), Some(Rgba::new(10, 20, 30, 255)));
        assert_eq!(img.pixel(1, 0), Some(Rgba::new(40, 50, 60, 128)));
        assert_eq!(img.pixel(2, 0), Some(Rgba::new(70, 80, 90, 0)));
        // Index 3 has no tRNS entry and is opaque.
        assert_eq!(img.pixel(3, 0), Some(Rgba::new(100, 110, 120, 255)));
    }

    // tRNS with grey compares the raw sample value.
    let img = decode_rows(2, 1, 8, 0, &[vec![5, 6]], None, Some(&[0, 5])).unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::new(5, 5, 5, 0)));
    assert_eq!(img.pixel(1, 0), Some(Rgba::new(6, 6, 6, 255)));
    let img = decode_rows(
        2,
        1,
        16,
        0,
        &[vec![0x1234, 0x1200]],
        None,
        Some(&[0x12, 0x34]),
    )
    .unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::new(0x12, 0x12, 0x12, 0)));
    assert_eq!(img.pixel(1, 0), Some(Rgba::new(0x12, 0x12, 0x12, 255)));

    // tRNS with RGB compares all three raw samples.
    let img = decode_rows(
        2,
        1,
        8,
        2,
        &[vec![1, 2, 3, 4, 5, 6]],
        None,
        Some(&[0, 1, 0, 2, 0, 3]),
    )
    .unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::new(1, 2, 3, 0)));
    assert_eq!(img.pixel(1, 0), Some(Rgba::new(4, 5, 6, 255)));
}

fn adam7_raw_rgba(w: u32, h: u32, pixels: &[Rgba]) -> Vec<u8> {
    let mut raw = Vec::new();
    let mut next_filter = 0usize;
    for pass in PASSES {
        let (pw, ph) = pass_size(w, h, pass);
        if pw == 0 || ph == 0 {
            continue;
        }
        let (x0, y0, dx, dy) = pass;
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for py in 0..ph {
            let mut row = Vec::new();
            for px in 0..pw {
                let p = pixels[((y0 + py * dy) * w + (x0 + px * dx)) as usize];
                row.extend_from_slice(&[p.r, p.g, p.b, p.a]);
            }
            rows.push(row);
        }
        let filters: Vec<u8> = (0..ph)
            .map(|i| ((next_filter + i as usize) % 5) as u8)
            .collect();
        next_filter += ph as usize;
        raw.extend_from_slice(&filtered_scanlines(&rows, 4, &filters));
    }
    raw
}

#[test]
fn adam7_interlaced_images_match_expected_pixels() {
    for &(w, h) in &[(9u32, 8u32), (5, 3), (3, 2), (1, 1)] {
        let pixels: Vec<Rgba> = (0..w * h)
            .map(|i| {
                let x = i % w;
                let y = i / w;
                Rgba::new(
                    ((x * 37 + y * 11) % 251) as u8,
                    ((y * 53 + x * 3) % 241) as u8,
                    ((x * y * 7 + x) % 239) as u8,
                    (200 + (x + y) % 55) as u8,
                )
            })
            .collect();
        let raw = adam7_raw_rgba(w, h, &pixels);
        let png = build_png(w, h, 8, 6, 1, None, None, &raw);
        let img = decode(&png).unwrap();
        for (i, &want) in pixels.iter().enumerate() {
            let x = (i as u32) % w;
            let y = (i as u32) / w;
            assert_eq!(img.pixel(x, y), Some(want), "{w}x{h} pixel {x},{y}");
        }
    }
}

fn decode_with_ihdr(ihdr: &[u8], raw: &[u8]) -> Result<Image, Error> {
    let z = zlib_stored(raw);
    let png = png_from_chunks(&[(b"IHDR", ihdr), (b"IDAT", &z), (b"IEND", &[])]);
    decode(&png)
}

#[test]
fn malformed_files_are_rejected_with_specific_errors() {
    let raw = filtered_scanlines(&[vec![1, 2, 3]], 3, &[0]);
    let base = build_png(1, 1, 8, 2, 0, None, None, &raw);
    let img = decode(&base).unwrap();
    assert_eq!(img.pixel(0, 0), Some(Rgba::rgb(1, 2, 3)));

    assert_eq!(decode(b"not a png").unwrap_err(), Error::BadSignature);
    assert_eq!(decode(&base[..12]).unwrap_err(), Error::Truncated);
    assert_eq!(
        decode(&base[..base.len() - 3]).unwrap_err(),
        Error::Truncated
    );
    let mut bad = base.clone();
    bad[16] ^= 0x40;
    assert_eq!(decode(&bad).unwrap_err(), Error::CrcMismatch);
    let mut trailing = base.clone();
    trailing.push(0);
    assert_eq!(decode(&trailing).unwrap_err(), Error::TrailingData);

    // IHDR validation.
    assert_eq!(decode_with_ihdr(&[0; 12], &[]).unwrap_err(), Error::BadIhdr);
    assert_eq!(
        decode_with_ihdr(&ihdr_payload(0, 1, 8, 2, 0), &[]).unwrap_err(),
        Error::BadIhdr
    );
    assert_eq!(
        decode_with_ihdr(&ihdr_payload(16385, 1, 8, 2, 0), &[]).unwrap_err(),
        Error::TooLarge
    );
    assert_eq!(
        decode_with_ihdr(&ihdr_payload(16384, 16384, 8, 2, 0), &[]).unwrap_err(),
        Error::TooLarge
    );
    let mut h = ihdr_payload(1, 1, 8, 2, 0);
    h[10] = 1;
    assert_eq!(decode_with_ihdr(&h, &[]).unwrap_err(), Error::BadIhdr);
    let mut h = ihdr_payload(1, 1, 8, 2, 0);
    h[11] = 1;
    assert_eq!(decode_with_ihdr(&h, &[]).unwrap_err(), Error::BadIhdr);
    let mut h = ihdr_payload(1, 1, 8, 2, 0);
    h[12] = 2;
    assert_eq!(decode_with_ihdr(&h, &[]).unwrap_err(), Error::BadIhdr);
    let mut h = ihdr_payload(1, 1, 8, 2, 0);
    h[9] = 1;
    assert_eq!(
        decode_with_ihdr(&h, &[]).unwrap_err(),
        Error::UnsupportedColorType
    );
    let mut h = ihdr_payload(1, 1, 8, 2, 0);
    h[8] = 4;
    assert_eq!(
        decode_with_ihdr(&h, &[]).unwrap_err(),
        Error::UnsupportedBitDepth
    );
    assert_eq!(
        decode_with_ihdr(&ihdr_payload(1, 1, 16, 3, 0), &[]).unwrap_err(),
        Error::UnsupportedBitDepth
    );

    // Chunk order and required chunks.
    let ihdr = ihdr_payload(1, 1, 8, 2, 0);
    let z = zlib_stored(&raw);
    let png = png_from_chunks(&[(b"IDAT", &z), (b"IEND", &[])]);
    assert_eq!(decode(&png).unwrap_err(), Error::MissingIhdr);
    let png = png_from_chunks(&[
        (b"IHDR", &ihdr),
        (b"IHDR", &ihdr),
        (b"IDAT", &z),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap_err(), Error::DuplicateIhdr);
    let png = png_from_chunks(&[
        (b"IHDR", &ihdr),
        (b"ABCD", &[]),
        (b"IDAT", &z),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap_err(), Error::UnknownCriticalChunk);
    let png = png_from_chunks(&[
        (b"IHDR", &ihdr),
        (b"ab1d", &[]),
        (b"IDAT", &z),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadChunk);
    let png = png_from_chunks(&[(b"IHDR", &ihdr), (b"IDAT", &z)]);
    assert_eq!(decode(&png).unwrap_err(), Error::MissingIend);
    let png = png_from_chunks(&[(b"IHDR", &ihdr), (b"IEND", &[])]);
    assert_eq!(decode(&png).unwrap_err(), Error::MissingIdat);
    let png = png_from_chunks(&[(b"IHDR", &ihdr), (b"IDAT", &z), (b"IEND", b"x")]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadChunk);
    let png = png_from_chunks(&[
        (b"IHDR", &ihdr),
        (b"IDAT", &z),
        (b"tEXt", &[]),
        (b"IDAT", &z),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadOrder);
    // Ancillary chunks are skipped, including between IDAT and IEND.
    let png = png_from_chunks(&[
        (b"IHDR", &ihdr),
        (b"tEXt", b"a\0b"),
        (b"IDAT", &z),
        (b"tEXt", &[]),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap().pixel(0, 0), Some(Rgba::rgb(1, 2, 3)));

    // Palette and transparency rules.
    let pal_raw = [0u8, 0];
    let pal_z = zlib_stored(&pal_raw);
    let pal_ihdr = ihdr_payload(1, 1, 1, 3, 0);
    let png = png_from_chunks(&[(b"IHDR", &pal_ihdr), (b"IDAT", &pal_z), (b"IEND", &[])]);
    assert_eq!(decode(&png).unwrap_err(), Error::MissingPalette);
    let png = png_from_chunks(&[
        (b"IHDR", &pal_ihdr),
        (b"PLTE", &[1, 2, 3, 4]),
        (b"IDAT", &pal_z),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadPalette);
    let png = build_png(1, 1, 1, 3, 0, Some(&[10, 20, 30]), None, &[0, 0x80]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadPalette);
    let png = png_from_chunks(&[
        (b"IHDR", &pal_ihdr),
        (b"PLTE", &[1, 2, 3]),
        (b"PLTE", &[1, 2, 3]),
        (b"IDAT", &pal_z),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadPalette);
    let png = png_from_chunks(&[
        (b"IHDR", &pal_ihdr),
        (b"PLTE", &[1, 2, 3]),
        (b"IDAT", &pal_z),
        (b"PLTE", &[1, 2, 3]),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadOrder);
    let png = build_png(1, 1, 8, 6, 0, Some(&[1, 2, 3]), None, &raw);
    assert_eq!(decode(&png).unwrap_err(), Error::BadPalette);
    let png = build_png(1, 1, 8, 0, 0, None, Some(&[1]), &[0, 5]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadTransparency);
    let png = build_png(1, 1, 8, 6, 0, None, Some(&[1]), &[0, 1, 2, 3, 4]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadTransparency);
    let png = png_from_chunks(&[
        (b"IHDR", &pal_ihdr),
        (b"PLTE", &[1, 2, 3]),
        (b"tRNS", &[255, 0]),
        (b"IDAT", &pal_z),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadTransparency);
    let png = png_from_chunks(&[
        (b"IHDR", &pal_ihdr),
        (b"tRNS", &[255]),
        (b"PLTE", &[1, 2, 3]),
        (b"IDAT", &pal_z),
        (b"IEND", &[]),
    ]);
    assert_eq!(decode(&png).unwrap_err(), Error::MissingPalette);

    // zlib stream and filter errors.
    let png = build_png_with_z(1, 1, 8, 2, 0, None, None, &[0x79, 0x9C, 0, 0, 0, 0]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadZlibHeader);
    let png = build_png_with_z(1, 1, 8, 2, 0, None, None, &[0x78, 0x20, 0, 0, 0, 0]);
    assert_eq!(decode(&png).unwrap_err(), Error::UnsupportedDictionary);
    let png = build_png_with_z(1, 1, 8, 2, 0, None, None, &[0x78, 0x01, 0x07, 0, 0, 0, 0]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadDeflate);
    let png = build_png_with_z(1, 1, 8, 2, 0, None, None, &[0x78, 0x01]);
    assert_eq!(decode(&png).unwrap_err(), Error::Truncated);
    let mut bad_adler = zlib_stored(&raw);
    let last = bad_adler.len() - 1;
    bad_adler[last] ^= 1;
    let png = build_png_with_z(1, 1, 8, 2, 0, None, None, &bad_adler);
    assert_eq!(decode(&png).unwrap_err(), Error::AdlerMismatch);
    let mut short_z = zlib_stored(&raw);
    short_z.truncate(short_z.len() - 1);
    let png = build_png_with_z(1, 1, 8, 2, 0, None, None, &short_z);
    assert_eq!(decode(&png).unwrap_err(), Error::Truncated);
    let mut extra_z = zlib_stored(&raw);
    extra_z.push(0);
    let png = build_png_with_z(1, 1, 8, 2, 0, None, None, &extra_z);
    assert_eq!(decode(&png).unwrap_err(), Error::TrailingData);
    let png = build_png(1, 1, 8, 2, 0, None, None, &[5, 1, 2, 3]);
    assert_eq!(decode(&png).unwrap_err(), Error::BadFilter);
    let png = build_png(1, 1, 8, 2, 0, None, None, &[]);
    assert_eq!(decode(&png).unwrap_err(), Error::DataSize);
    let png = build_png(1, 1, 8, 2, 0, None, None, &[0, 1, 2, 3, 4]);
    assert_eq!(decode(&png).unwrap_err(), Error::DataSize);
}

#[test]
fn fuzz_decode_and_inflate_never_panic() {
    let base_rgb = include_bytes!("../../../xtask/testdata/foreign-rgb.png");
    let base_rgba = include_bytes!("../../../xtask/testdata/foreign-rgba.png");
    let mut x: u64 = 0xfeed_face_dead_beef;
    let mut rnd = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for i in 0..1500u32 {
        let input: Vec<u8> = if i % 4 == 0 {
            let n = (rnd() % 128) as usize;
            (0..n).map(|_| rnd() as u8).collect()
        } else {
            let src: &[u8] = if i % 8 < 4 {
                &base_rgb[..]
            } else {
                &base_rgba[..]
            };
            let mut v = src.to_vec();
            let flips = 1 + (rnd() % 5) as usize;
            for _ in 0..flips {
                let idx = (rnd() as usize) % v.len();
                v[idx] ^= (rnd() as u8) | 1;
            }
            if i % 11 == 0 {
                let cut = (rnd() as usize) % v.len();
                v.truncate(cut);
            }
            v
        };
        let _ = decode(&input);
        let n = (rnd() % 96) as usize;
        let raw: Vec<u8> = (0..n).map(|_| rnd() as u8).collect();
        let _ = inflate(&raw, 4096);
    }

    // Well-formed chunks with valid CRCs but random headers, palettes, tRNS
    // and pixel data reach the deeper decoder paths.
    for _ in 0..400 {
        let w = (rnd() % 12 + 1) as u32;
        let h = (rnd() % 12 + 1) as u32;
        let depths = [1u8, 2, 4, 8, 16];
        let bd = depths[(rnd() % 5) as usize];
        let ct = (rnd() % 7) as u8;
        let interlace = (rnd() % 2) as u8;
        let raw_len = (rnd() % 80) as usize;
        let raw: Vec<u8> = (0..raw_len).map(|_| rnd() as u8).collect();
        let z = zlib_stored(&raw);
        let plte = if rnd() % 2 == 0 {
            let n = (rnd() % 6 + 1) as usize;
            let p: Vec<u8> = (0..n * 3).map(|_| rnd() as u8).collect();
            Some(p)
        } else {
            None
        };
        let trns = if rnd() % 3 == 0 {
            let n = (rnd() % 4) as usize;
            let t: Vec<u8> = (0..n).map(|_| rnd() as u8).collect();
            Some(t)
        } else {
            None
        };
        let png = build_png_with_z(
            w,
            h,
            bd,
            ct,
            interlace,
            plte.as_deref(),
            trns.as_deref(),
            &z,
        );
        let _ = decode(&png);
    }
}

#[test]
fn scaled_image_replicates_pixels_and_rejects_bad_sizes() {
    let img = Image {
        width: 2,
        height: 2,
        pixels: vec![
            Rgba::new(1, 2, 3, 4),
            Rgba::new(5, 6, 7, 8),
            Rgba::new(9, 10, 11, 12),
            Rgba::new(13, 14, 15, 16),
        ],
    };
    let big = img.scaled(3).unwrap();
    assert_eq!((big.width(), big.height()), (6, 6));
    for y in 0..6 {
        for x in 0..6 {
            assert_eq!(big.pixel(x, y), img.pixel(x / 3, y / 3));
        }
    }
    assert_eq!(img.scaled(1).unwrap(), img);
    assert!(img.scaled(0).is_none());
    assert!(img.scaled(u32::MAX).is_none());
}

#[test]
fn a_large_picture_is_made_smaller_as_it_is_unpacked() {
    // Each two by two pixels come to one: the mean of them, by how opaque they are.
    let row = |all: [[u8; 4]; 3]| all.concat();
    let (a, b) = ([200, 0, 0, 255], [0, 100, 0, 255]);
    let rows = [
        row([a, b, [9, 9, 9, 255]]),
        row([a, [50, 60, 70, 0], [11, 11, 11, 255]]),
        row([a, a, b]),
    ];
    let raw = filtered_scanlines(&rows, 4, &[1, 4, 3]);
    let png = build_png(3, 3, 8, 6, 0, None, None, &raw);
    let small = decode_within(&png, 4).unwrap();
    assert_eq!((small.width(), small.height()), (2, 2));
    let want = [
        Rgba::new(133, 33, 0, 191),
        Rgba::new(10, 10, 10, 255),
        Rgba::new(200, 0, 0, 255),
        Rgba::new(0, 100, 0, 255),
    ];
    assert_eq!(small.pixels(), want);
    assert_eq!(decode_within(&png, 9).unwrap(), decode(&png).unwrap());
    // One whose rows are mixed is not, and there is an end to how small.
    let pixels = [Rgba::new(1, 2, 3, 255); 9];
    let mixed = build_png(3, 3, 8, 6, 1, None, None, &adam7_raw_rgba(3, 3, &pixels));
    assert_eq!(decode_within(&mixed, 4), Err(Error::TooLarge));
    assert_eq!(shrink_for(8000, 2000, 249_999), None);
    assert_eq!(shrink_for(8000, 2000, 250_000), Some(8));
}

#[test]
fn a_long_picture_is_unpacked_piece_by_piece() {
    // Longer than what is kept while it is passed on, with copies from far back.
    let (w, h) = (700u32, 900u32);
    let rows: Vec<Vec<u8>> = (0..h)
        .map(|y| {
            (0..w)
                .flat_map(|x| [(x * y) as u8, (x + y) as u8, y as u8])
                .collect()
        })
        .collect();
    let filters: Vec<u8> = (0..h).map(|y| (y % 5) as u8).collect();
    let png = build_png(
        w,
        h,
        8,
        2,
        0,
        None,
        None,
        &filtered_scanlines(&rows, 3, &filters),
    );
    let image = decode(&png).unwrap();
    for (y, row) in rows.iter().enumerate() {
        for x in 0..w as usize {
            let p = image.pixel(x as u32, y as u32).unwrap();
            assert_eq!([p.r, p.g, p.b], row[3 * x..3 * x + 3]);
        }
    }
}

#[test]
fn copies_from_far_back_are_found_when_the_rest_has_been_let_go() {
    // Three rows of noise in black and white, ten times over: each copied from 30 003
    // bytes before. Made with Python's zlib.
    let image = decode(include_bytes!("../testdata/far.png")).unwrap();
    assert_eq!((image.width(), image.height()), (10_000, 30));
    let grey: Vec<u8> = image.pixels().iter().map(|p| p.r).collect();
    let (first, rest) = grey.split_at(30_000);
    assert_eq!(crc32(first), 757539771);
    assert!(rest.chunks(30_000).all(|three| three == first));
}
