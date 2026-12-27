// SPDX-License-Identifier: Apache-2.0
//! A site's own little picture, made into a PNG whatever it came as: PNG as it is, and
//! the `.ico` files most sites still have. What cannot be read gives nothing.

use crate::{adler32, crc32};
use alloc::vec;
use alloc::vec::Vec;

/// The most bytes of a picture that is kept, and the widest it may be.
pub const MOST_ICON: usize = 64 * 1024;
const WIDEST: u32 = 256;
/// The size looked for in a file that holds several: sharp at twice the size shown.
const WANTED: u32 = 48;
/// A bitmap is made no larger than this: stored unpacked, more would be too much.
const MOST_SIDE: usize = 64;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn le16(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at.checked_add(2)?)?;
    Some(u32::from(u16::from_le_bytes([b[0], b[1]])))
}

fn le32(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A PNG of the picture in `data`.
pub fn png_of(data: &[u8]) -> Option<Vec<u8>> {
    if data.starts_with(PNG) {
        if data.len() > MOST_ICON {
            return None;
        }
        // Its size is asked before it is unpacked, and then it must unpack.
        let side = |at: usize| {
            data.get(at..at + 4)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        };
        let (w, h) = (side(16)?, side(20)?);
        let fits = (1..=WIDEST).contains(&w) && (1..=WIDEST).contains(&h);
        return (fits && crate::decode(data).is_ok()).then(|| data.to_vec());
    }
    // An icon file: two zero bytes, a one, how many pictures, and sixteen bytes for each.
    if le16(data, 0)? != 0 || le16(data, 2)? != 1 {
        return None;
    }
    let count = le16(data, 4)?.min(64) as usize;
    let mut found: Vec<(u32, u32, &[u8])> = (0..count)
        .filter_map(|i| {
            let at = 6 + 16 * i;
            let side = match *data.get(at)? {
                0 => 256,
                n => u32::from(n),
            };
            let depth = le16(data, at + 6)?;
            let (size, from) = (le32(data, at + 8)? as usize, le32(data, at + 12)? as usize);
            Some((side, depth, data.get(from..from.checked_add(size)?)?))
        })
        .collect();
    // Nearest the size wanted, one no smaller first, and then the one with most colours.
    found.sort_by_key(|&(side, depth, _)| {
        (side < WANTED, side.abs_diff(WANTED), 64 - depth.min(64))
    });
    found
        .into_iter()
        .find_map(|(_, _, picture)| match picture.starts_with(PNG) {
            true => png_of(picture),
            false => bitmap(picture),
        })
}

/// A bitmap as an icon file holds it: a header, the colours if they are numbered, the
/// rows from the bottom up, and a bit for each pixel that is to be seen through.
fn bitmap(data: &[u8]) -> Option<Vec<u8>> {
    let header = le32(data, 0)? as usize;
    let (w, h) = (le32(data, 4)?, le32(data, 8)? / 2);
    let depth = le16(data, 14)?;
    let packed = le32(data, 16)?;
    let fits = (1..=WIDEST).contains(&w) && (1..=WIDEST).contains(&h);
    if header < 40 || !fits || packed != 0 || ![1, 4, 8, 24, 32].contains(&depth) {
        return None;
    }
    let numbered = match depth {
        1 | 4 | 8 => match le32(data, 32)? {
            0 => 1usize << depth,
            n => (n as usize).min(1 << depth),
        },
        _ => 0,
    };
    let colours = data.get(header..header.checked_add(4 * numbered)?)?;
    let (w, h) = (w as usize, h as usize);
    let row = (w * depth as usize).div_ceil(32) * 4;
    let through = w.div_ceil(32) * 4;
    let from = header + colours.len();
    let pixels = data.get(from..from + row * h)?;
    let mask = data.get(from + row * h..from + row * h + through * h);
    // One of 32 bits may say how much is seen through itself; all zero says it does not.
    let own = depth == 32 && pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    let mut rgba = Vec::with_capacity(h * (1 + w * 4));
    for y in 0..h {
        // The first byte of a row of a PNG says how it is filtered: not at all.
        rgba.push(0);
        let line = &pixels[(h - 1 - y) * row..][..row];
        for x in 0..w {
            let (b, g, r, a) = match depth {
                32 => {
                    let p = &line[4 * x..4 * x + 4];
                    (p[0], p[1], p[2], p[3])
                }
                24 => (line[3 * x], line[3 * x + 1], line[3 * x + 2], 255),
                _ => {
                    let bits = depth as usize;
                    let shift = 8 - bits - (x * bits) % 8;
                    let n = usize::from(line[x * bits / 8] >> shift) & ((1 << bits) - 1);
                    let c = colours.get(4 * n..4 * n + 3)?;
                    (c[0], c[1], c[2], 255)
                }
            };
            let hidden =
                mask.is_some_and(|m| m[(h - 1 - y) * through + x / 8] >> (7 - x % 8) & 1 == 1);
            let a = match own {
                true => a,
                false if hidden => 0,
                false => 255,
            };
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    let (w, h, rows) = smaller(w, h, rgba);
    let png = png_from(w as u32, h as u32, &rows)?;
    (png.len() <= MOST_ICON).then_some(png)
}

/// A picture wider or taller than is ever shown, every so-many of its pixels taken.
fn smaller(w: usize, h: usize, rows: Vec<u8>) -> (usize, usize, Vec<u8>) {
    let step = w.max(h).div_ceil(MOST_SIDE);
    if step <= 1 {
        return (w, h, rows);
    }
    let (nw, nh) = (w.div_ceil(step), h.div_ceil(step));
    let mut out = Vec::with_capacity(nh * (1 + nw * 4));
    for y in 0..nh {
        out.push(0);
        for x in 0..nw {
            let at = y * step * (1 + w * 4) + 1 + x * step * 4;
            out.extend_from_slice(&rows[at..at + 4]);
        }
    }
    (nw, nh, out)
}

/// The rows, each with its filter byte, as a PNG: stored as they are, not packed.
pub fn png_from(w: u32, h: u32, rows: &[u8]) -> Option<Vec<u8>> {
    let mut z = vec![0x78, 0x01];
    let blocks = rows.len().div_ceil(0xffff);
    for (i, block) in rows.chunks(0xffff).enumerate() {
        z.push(u8::from(i + 1 == blocks));
        let length = u16::try_from(block.len()).ok()?;
        z.extend_from_slice(&length.to_le_bytes());
        z.extend_from_slice(&(!length).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(rows).to_be_bytes());
    let mut head = Vec::new();
    head.extend_from_slice(&w.to_be_bytes());
    head.extend_from_slice(&h.to_be_bytes());
    head.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = PNG.to_vec();
    for (kind, body) in [(b"IHDR", head), (b"IDAT", z), (b"IEND", Vec::new())] {
        out.extend_from_slice(&u32::try_from(body.len()).ok()?.to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(&body);
        let sum = crc32(&out[start..]);
        out.extend_from_slice(&sum.to_be_bytes());
    }
    Some(out)
}
