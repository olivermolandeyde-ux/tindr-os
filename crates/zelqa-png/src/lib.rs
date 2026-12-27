// SPDX-License-Identifier: Apache-2.0
//! A small, defensive PNG decoder with its own zlib/deflate reader.
//!
//! Supports 8-bit and 16-bit RGB/RGBA/grey/grey+alpha, all palette depths,
//! tRNS transparency, all five row filters and Adam7 interlacing. Every offset
//! and length is bounds checked; hostile input returns an [`Error`], never a
//! panic (fuzzed in the tests). Output is always 8-bit RGBA.
//!
//! Limits: images are at most [`MAX_DIMENSION`] pixels per side and
//! [`MAX_PIXELS`] pixels in total. Deflate supports stored, fixed-Huffman and
//! dynamic-Huffman blocks.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod ico;

use alloc::vec::Vec;
use core::fmt;

#[cfg(test)]
mod tests;

/// Largest accepted image side, in pixels.
pub const MAX_DIMENSION: u32 = 16_384;
/// Largest accepted image size, in pixels.
pub const MAX_PIXELS: u64 = 16_777_216;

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
const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Adam7 pass geometry: start x, start y, x step, y step.
const PASSES: [(u32, u32, u32, u32); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

/// Decoder failure. Every variant names a specific rejected input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The 8-byte PNG signature is wrong or missing.
    BadSignature,
    /// The input ended inside a signature, chunk, header or deflate stream.
    Truncated,
    /// A chunk CRC does not match its type and payload.
    CrcMismatch,
    /// A chunk has an invalid type or an unexpected payload length.
    BadChunk,
    /// A chunk appears before IHDR.
    MissingIhdr,
    /// More than one IHDR chunk.
    DuplicateIhdr,
    /// IHDR has a zero dimension, a bad method or a bad length.
    BadIhdr,
    /// IHDR names a colour type PNG does not define.
    UnsupportedColorType,
    /// IHDR pairs this colour type with a bit depth PNG does not allow.
    UnsupportedBitDepth,
    /// Chunk order is invalid (for example PLTE after IDAT, or a second IDAT run).
    BadOrder,
    /// An unknown critical chunk (upper-case first letter) was found.
    UnknownCriticalChunk,
    /// An indexed image has no PLTE chunk.
    MissingPalette,
    /// PLTE is malformed, duplicated, forbidden for this colour type, or an index is out of range.
    BadPalette,
    /// tRNS is malformed, duplicated or used where it is forbidden.
    BadTransparency,
    /// No IDAT chunk was found.
    MissingIdat,
    /// The input ended without an IEND chunk.
    MissingIend,
    /// Bytes follow IEND, or a zlib stream has trailing bytes.
    TrailingData,
    /// The zlib header is malformed.
    BadZlibHeader,
    /// The zlib stream asks for a preset dictionary, which PNG never uses.
    UnsupportedDictionary,
    /// The zlib Adler-32 checksum does not match the inflated bytes.
    AdlerMismatch,
    /// A deflate block is malformed or truncated.
    BadDeflate,
    /// A Huffman code or code-length table is invalid.
    BadHuffman,
    /// The allocation for the decoded pixels failed.
    OutOfMemory,
    /// The image is larger than [`MAX_DIMENSION`] or [`MAX_PIXELS`], or context data is too large.
    TooLarge,
    /// Inflated or filtered bytes do not have the size IHDR implies.
    DataSize,
    /// A row uses a filter outside 0..=4.
    BadFilter,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::BadSignature => "not a PNG (bad signature)",
            Error::Truncated => "PNG data is truncated",
            Error::CrcMismatch => "PNG chunk CRC mismatch",
            Error::BadChunk => "PNG chunk has an invalid type or length",
            Error::MissingIhdr => "PNG IHDR chunk is missing or not first",
            Error::DuplicateIhdr => "PNG has more than one IHDR chunk",
            Error::BadIhdr => "PNG IHDR fields are invalid",
            Error::UnsupportedColorType => "PNG colour type is not supported",
            Error::UnsupportedBitDepth => "PNG bit depth is not valid for this colour type",
            Error::BadOrder => "PNG chunks are in an invalid order",
            Error::UnknownCriticalChunk => "PNG has an unknown critical chunk",
            Error::MissingPalette => "indexed PNG has no palette",
            Error::BadPalette => "PNG palette is invalid",
            Error::BadTransparency => "PNG tRNS chunk is invalid",
            Error::MissingIdat => "PNG has no image data",
            Error::MissingIend => "PNG has no IEND chunk",
            Error::TrailingData => "PNG or zlib stream has trailing bytes",
            Error::BadZlibHeader => "PNG zlib header is invalid",
            Error::UnsupportedDictionary => "PNG zlib stream uses a preset dictionary",
            Error::AdlerMismatch => "PNG zlib Adler-32 mismatch",
            Error::BadDeflate => "PNG deflate stream is invalid",
            Error::BadHuffman => "PNG deflate Huffman table is invalid",
            Error::OutOfMemory => "not enough memory for the decoded PNG",
            Error::TooLarge => "PNG dimensions exceed the decoder limit",
            Error::DataSize => "PNG pixel data has the wrong size",
            Error::BadFilter => "PNG row uses an unknown filter",
        })
    }
}

/// One decoded pixel, 8 bits per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Rgba { r, g, b, a }
    }

    /// Opaque pixel from RGB channels.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Rgba { r, g, b, a: 255 }
    }

    /// `0x00RRGGBB`, the same layout as the shared canvas pixels.
    pub const fn to_rgb24(self) -> u32 {
        (self.r as u32) << 16 | (self.g as u32) << 8 | self.b as u32
    }
}

/// A decoded image, row-major RGBA pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    pixels: Vec<Rgba>,
}

impl Image {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[Rgba] {
        &self.pixels
    }

    /// Pixel at (`x`, `y`), or `None` when outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<Rgba> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.pixels.get((y * self.width + x) as usize).copied()
    }

    /// Scales the image by an integer HiDPI factor with nearest-neighbour
    /// sampling: each logical pixel becomes a `factor × factor` block.
    /// Returns `None` for factor 0, overflowing sizes or failed allocation.
    pub fn scaled(&self, factor: u32) -> Option<Image> {
        if factor == 0 {
            return None;
        }
        let width = self.width.checked_mul(factor)?;
        let height = self.height.checked_mul(factor)?;
        let n = usize::try_from(u64::from(width).checked_mul(u64::from(height))?).ok()?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(n).ok()?;
        pixels.resize(n, Rgba::new(0, 0, 0, 0));
        let sw = self.width as usize;
        let dw = width as usize;
        let f = factor as usize;
        for y in 0..self.height as usize {
            for x in 0..sw {
                let px = self.pixels[y * sw + x];
                let dx = x * f;
                let dy = y * f;
                for yy in 0..f {
                    let row = (dy + yy) * dw;
                    for xx in 0..f {
                        pixels[row + dx + xx] = px;
                    }
                }
            }
        }
        Some(Image {
            width,
            height,
            pixels,
        })
    }
}

/// CRC-32 (IEEE 802.3, reflected polynomial `0xEDB88320`) as PNG chunks use.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Adler-32 checksum as zlib streams use.
pub fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 bytes is the most that cannot overflow u32 before a modulo.
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    (b << 16) | a
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
}

impl BitReader<'_> {
    fn bit(&mut self) -> Result<u32, Error> {
        let byte = *self.data.get(self.pos).ok_or(Error::BadDeflate)?;
        let b = (u32::from(byte) >> self.bit) & 1;
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.pos += 1;
        }
        Ok(b)
    }

    fn bits(&mut self, n: u32) -> Result<u32, Error> {
        let mut v = 0u32;
        for i in 0..n {
            v |= self.bit()? << i;
        }
        Ok(v)
    }

    fn align(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.pos += 1;
        }
    }
}

/// Canonical Huffman decoding table (from the deflate specification, RFC 1951).
#[derive(Debug)]
struct Huffman {
    count: [u16; 16],
    symbol: Vec<u16>,
}

impl Huffman {
    fn build(lengths: &[u8]) -> Result<Self, Error> {
        let mut count = [0u16; 16];
        for &l in lengths {
            if l > 15 {
                return Err(Error::BadHuffman);
            }
            count[usize::from(l)] += 1;
        }
        // Reject oversubscribed trees. Incomplete trees are allowed (a single
        // symbol may have a one-bit code); decoding an unused branch fails.
        let mut left: i32 = 1;
        for &c in &count[1..] {
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Err(Error::BadHuffman);
            }
        }
        let mut offset = [0u16; 16];
        let mut next = 0u16;
        for len in 1..16 {
            offset[len] = next;
            next += count[len];
        }
        let mut symbol = alloc::vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                let slot = usize::from(offset[usize::from(l)]);
                if let Some(s) = symbol.get_mut(slot) {
                    *s = sym as u16;
                }
                offset[usize::from(l)] += 1;
            }
        }
        Ok(Huffman { count, symbol })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, Error> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index = 0usize;
        for len in 1..=15 {
            code |= br.bit()? as i32;
            let count = i32::from(self.count[len]);
            let delta = code - first;
            if delta >= 0 && delta < count {
                return self
                    .symbol
                    .get(index + delta as usize)
                    .copied()
                    .ok_or(Error::BadHuffman);
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Error::BadHuffman)
    }
}

fn fixed_tables() -> Result<(Huffman, Huffman), Error> {
    let mut lit = [0u8; 288];
    lit[..144].fill(8);
    lit[144..256].fill(9);
    lit[256..280].fill(7);
    lit[280..].fill(8);
    let dist = [5u8; 32];
    Ok((Huffman::build(&lit)?, Huffman::build(&dist)?))
}

fn dynamic_tables(br: &mut BitReader<'_>) -> Result<(Huffman, Huffman), Error> {
    let hlit = br.bits(5)? as usize + 257;
    let hdist = br.bits(5)? as usize + 1;
    let hclen = br.bits(4)? as usize + 4;
    let mut cl_lengths = [0u8; 19];
    for &idx in CL_ORDER.iter().take(hclen) {
        cl_lengths[idx] = br.bits(3)? as u8;
    }
    let cl_tree = Huffman::build(&cl_lengths)?;
    let total = hlit + hdist;
    let mut lengths: Vec<u8> = Vec::new();
    lengths
        .try_reserve_exact(total)
        .map_err(|_| Error::OutOfMemory)?;
    while lengths.len() < total {
        let sym = cl_tree.decode(br)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths.last().ok_or(Error::BadHuffman)?;
                let repeat = br.bits(2)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(Error::BadHuffman);
                }
                for _ in 0..repeat {
                    lengths.push(prev);
                }
            }
            17 => {
                let repeat = br.bits(3)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(Error::BadHuffman);
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = br.bits(7)? as usize + 11;
                if lengths.len() + repeat > total {
                    return Err(Error::BadHuffman);
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err(Error::BadHuffman),
        }
    }
    if lengths.get(256) == Some(&0) {
        return Err(Error::BadHuffman);
    }
    let lit = Huffman::build(&lengths[..hlit])?;
    let dist = Huffman::build(&lengths[hlit..])?;
    Ok((lit, dist))
}

fn decode_huffman_block(
    br: &mut BitReader<'_>,
    lit: &Huffman,
    dist: &Huffman,
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<(), Error> {
    loop {
        let sym = lit.decode(br)?;
        match sym {
            0..=255 => {
                if out.len() >= limit {
                    return Err(Error::DataSize);
                }
                out.push(sym as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let li = usize::from(sym - 257);
                let len = usize::from(LEN_BASE[li]) + br.bits(u32::from(LEN_EXTRA[li]))? as usize;
                let dsym = dist.decode(br)? as usize;
                if dsym >= 30 {
                    return Err(Error::BadDeflate);
                }
                let distance =
                    usize::from(DIST_BASE[dsym]) + br.bits(u32::from(DIST_EXTRA[dsym]))? as usize;
                if distance == 0 || distance > out.len() {
                    return Err(Error::BadDeflate);
                }
                if out.len().checked_add(len).ok_or(Error::DataSize)? > limit {
                    return Err(Error::DataSize);
                }
                for _ in 0..len {
                    let byte = out[out.len() - distance];
                    out.push(byte);
                }
            }
            _ => return Err(Error::BadDeflate),
        }
    }
}

/// Inflates a raw deflate stream (no zlib header) with output capped at `limit`.
///
/// Trailing bytes after the final block are ignored by this function; use the
/// PNG decoder for a complete zlib stream.
pub fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    inflate_at(data, limit).map(|(out, _)| out)
}

fn inflate_at(data: &[u8], limit: usize) -> Result<(Vec<u8>, usize), Error> {
    let mut br = BitReader {
        data,
        pos: 0,
        bit: 0,
    };
    let mut out = Vec::new();
    loop {
        let last = br.bits(1)?;
        match br.bits(2)? {
            0 => {
                br.align();
                let hdr = data.get(br.pos..br.pos + 4).ok_or(Error::BadDeflate)?;
                let len = u16::from_le_bytes([hdr[0], hdr[1]]);
                let nlen = u16::from_le_bytes([hdr[2], hdr[3]]);
                if len != !nlen {
                    return Err(Error::BadDeflate);
                }
                br.pos += 4;
                let len = usize::from(len);
                if out.len().checked_add(len).ok_or(Error::DataSize)? > limit {
                    return Err(Error::DataSize);
                }
                let body = data.get(br.pos..br.pos + len).ok_or(Error::BadDeflate)?;
                out.extend_from_slice(body);
                br.pos += len;
            }
            1 => {
                let (lit, dist) = fixed_tables()?;
                decode_huffman_block(&mut br, &lit, &dist, &mut out, limit)?;
            }
            2 => {
                let (lit, dist) = dynamic_tables(&mut br)?;
                decode_huffman_block(&mut br, &lit, &dist, &mut out, limit)?;
            }
            _ => return Err(Error::BadDeflate),
        }
        if last == 1 {
            br.align();
            return Ok((out, br.pos));
        }
    }
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn channels(color_type: u8) -> usize {
    match color_type {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        _ => 4,
    }
}

#[derive(Debug, Clone, Copy)]
struct Header {
    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    interlace: u8,
}

fn parse_ihdr(payload: &[u8]) -> Result<Header, Error> {
    if payload.len() != 13 {
        return Err(Error::BadIhdr);
    }
    let width = be32(payload, 0);
    let height = be32(payload, 4);
    if width == 0 || height == 0 {
        return Err(Error::BadIhdr);
    }
    if width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(Error::TooLarge);
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Error::TooLarge);
    }
    let bit_depth = payload[8];
    let color_type = payload[9];
    let depth_ok = match color_type {
        0 => matches!(bit_depth, 1 | 2 | 4 | 8 | 16),
        2 => matches!(bit_depth, 8 | 16),
        3 => matches!(bit_depth, 1 | 2 | 4 | 8),
        4 | 6 => matches!(bit_depth, 8 | 16),
        _ => return Err(Error::UnsupportedColorType),
    };
    if !depth_ok {
        return Err(Error::UnsupportedBitDepth);
    }
    if payload[10] != 0 || payload[11] != 0 || payload[12] > 1 {
        return Err(Error::BadIhdr);
    }
    Ok(Header {
        width,
        height,
        bit_depth,
        color_type,
        interlace: payload[12],
    })
}

fn row_bytes(width: u32, bits_per_pixel: usize) -> Result<usize, Error> {
    let bits = (width as usize)
        .checked_mul(bits_per_pixel)
        .ok_or(Error::TooLarge)?;
    Ok(bits.div_ceil(8))
}

fn pass_size(width: u32, height: u32, pass: (u32, u32, u32, u32)) -> (u32, u32) {
    let (x0, y0, dx, dy) = pass;
    if width <= x0 || height <= y0 {
        return (0, 0);
    }
    ((width - x0).div_ceil(dx), (height - y0).div_ceil(dy))
}

fn expected_raw_size(h: &Header) -> Result<usize, Error> {
    let bits = channels(h.color_type) * usize::from(h.bit_depth);
    if h.interlace == 0 {
        let stride = row_bytes(h.width, bits)?
            .checked_add(1)
            .ok_or(Error::TooLarge)?;
        stride.checked_mul(h.height as usize).ok_or(Error::TooLarge)
    } else {
        let mut total = 0usize;
        for pass in PASSES {
            let (pw, ph) = pass_size(h.width, h.height, pass);
            if pw == 0 || ph == 0 {
                continue;
            }
            let stride = row_bytes(pw, bits)?.checked_add(1).ok_or(Error::TooLarge)?;
            let part = stride.checked_mul(ph as usize).ok_or(Error::TooLarge)?;
            total = total.checked_add(part).ok_or(Error::TooLarge)?;
        }
        Ok(total)
    }
}

struct Info<'a> {
    width: u32,
    bit_depth: u8,
    color_type: u8,
    palette: &'a [u8],
    trns: Option<&'a [u8]>,
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i32::from(a) + i32::from(b) - i32::from(c);
    let pa = (p - i32::from(a)).abs();
    let pb = (p - i32::from(b)).abs();
    let pc = (p - i32::from(c)).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn read_sample(row: &[u8], index: usize, bit_depth: u8) -> u16 {
    match bit_depth {
        16 => {
            let hi = row[index * 2];
            let lo = row[index * 2 + 1];
            u16::from(hi) << 8 | u16::from(lo)
        }
        8 => u16::from(row[index]),
        _ => {
            let bit = index * usize::from(bit_depth);
            let shift = 8 - usize::from(bit_depth) - (bit % 8);
            let mask = (1u8 << bit_depth) - 1;
            u16::from((row[bit / 8] >> shift) & mask)
        }
    }
}

fn subbyte_to_8(v: u16, bit_depth: u8) -> u8 {
    match bit_depth {
        1 => (v * 255) as u8,
        2 => (v * 85) as u8,
        4 => (v * 17) as u8,
        _ => v as u8,
    }
}

fn sample_to_8(v: u16, bit_depth: u8) -> u8 {
    if bit_depth == 16 {
        (v >> 8) as u8
    } else {
        v as u8
    }
}

fn row_pixel(info: &Info<'_>, row: &[u8], col: usize) -> Result<Rgba, Error> {
    let bd = info.bit_depth;
    match info.color_type {
        0 => {
            let s = read_sample(row, col, bd);
            let g = if bd < 8 {
                subbyte_to_8(s, bd)
            } else {
                sample_to_8(s, bd)
            };
            let a = match info.trns {
                Some(t) if s == be16(t, 0) => 0,
                _ => 255,
            };
            Ok(Rgba::new(g, g, g, a))
        }
        2 => {
            let sr = read_sample(row, col * 3, bd);
            let sg = read_sample(row, col * 3 + 1, bd);
            let sb = read_sample(row, col * 3 + 2, bd);
            let a = match info.trns {
                Some(t) if sr == be16(t, 0) && sg == be16(t, 2) && sb == be16(t, 4) => 0,
                _ => 255,
            };
            Ok(Rgba::new(
                sample_to_8(sr, bd),
                sample_to_8(sg, bd),
                sample_to_8(sb, bd),
                a,
            ))
        }
        3 => {
            let idx = read_sample(row, col, bd) as usize;
            let entries = info.palette.len() / 3;
            if idx >= entries {
                return Err(Error::BadPalette);
            }
            let r = info.palette[idx * 3];
            let g = info.palette[idx * 3 + 1];
            let b = info.palette[idx * 3 + 2];
            let a = info.trns.and_then(|t| t.get(idx).copied()).unwrap_or(255);
            Ok(Rgba::new(r, g, b, a))
        }
        4 => {
            let sg = read_sample(row, col * 2, bd);
            let sa = read_sample(row, col * 2 + 1, bd);
            let g = sample_to_8(sg, bd);
            Ok(Rgba::new(g, g, g, sample_to_8(sa, bd)))
        }
        _ => {
            let sr = read_sample(row, col * 4, bd);
            let sg = read_sample(row, col * 4 + 1, bd);
            let sb = read_sample(row, col * 4 + 2, bd);
            let sa = read_sample(row, col * 4 + 3, bd);
            Ok(Rgba::new(
                sample_to_8(sr, bd),
                sample_to_8(sg, bd),
                sample_to_8(sb, bd),
                sample_to_8(sa, bd),
            ))
        }
    }
}

fn decode_pass(
    raw: &[u8],
    offset: &mut usize,
    info: &Info<'_>,
    pass: (u32, u32, u32, u32),
    pw: usize,
    ph: usize,
    pixels: &mut [Rgba],
) -> Result<(), Error> {
    let bits = channels(info.color_type) * usize::from(info.bit_depth);
    let bpp = (bits / 8).max(1);
    let stride = row_bytes(pw as u32, bits)?;
    let mut prev = alloc::vec![0u8; stride];
    let mut cur = alloc::vec![0u8; stride];
    let (x0, y0, dx, dy) = pass;
    for row_index in 0..ph {
        let filter = *raw.get(*offset).ok_or(Error::DataSize)?;
        *offset += 1;
        let end = offset.checked_add(stride).ok_or(Error::DataSize)?;
        let src = raw.get(*offset..end).ok_or(Error::DataSize)?;
        cur.copy_from_slice(src);
        *offset = end;
        if filter > 4 {
            return Err(Error::BadFilter);
        }
        if filter != 0 {
            for i in 0..stride {
                let a = if i >= bpp { cur[i - bpp] } else { 0 };
                let b = prev[i];
                let c = if i >= bpp { prev[i - bpp] } else { 0 };
                let predictor = match filter {
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    _ => paeth(a, b, c),
                };
                cur[i] = cur[i].wrapping_add(predictor);
            }
        }
        for col in 0..pw {
            let rgba = row_pixel(info, &cur, col)?;
            let x = x0 + col as u32 * dx;
            let y = y0 + row_index as u32 * dy;
            let i = (y * info.width + x) as usize;
            if let Some(dst) = pixels.get_mut(i) {
                *dst = rgba;
            }
        }
        core::mem::swap(&mut cur, &mut prev);
    }
    Ok(())
}

fn decode_zlib(z: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    if z.len() < 6 {
        return Err(Error::Truncated);
    }
    let cmf = z[0];
    let flg = z[1];
    if cmf & 0x0F != 8 || cmf >> 4 > 7 {
        return Err(Error::BadZlibHeader);
    }
    if (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 {
        return Err(Error::BadZlibHeader);
    }
    if flg & 0x20 != 0 {
        return Err(Error::UnsupportedDictionary);
    }
    let (raw, used) = inflate_at(&z[2..], limit)?;
    let end = 2usize.checked_add(used).ok_or(Error::Truncated)?;
    let adler_end = end.checked_add(4).ok_or(Error::Truncated)?;
    if adler_end > z.len() {
        return Err(Error::Truncated);
    }
    let stored = be32(z, end);
    if adler_end != z.len() {
        return Err(Error::TrailingData);
    }
    if adler32(&raw) != stored {
        return Err(Error::AdlerMismatch);
    }
    Ok(raw)
}

fn chunk_body(data: &[u8], pos: usize) -> Result<(&[u8; 4], &[u8], usize), Error> {
    if data.len() - pos < 12 {
        return Err(Error::Truncated);
    }
    let len = be32(data, pos) as usize;
    let end = pos
        .checked_add(12)
        .and_then(|v| v.checked_add(len))
        .ok_or(Error::Truncated)?;
    if end > data.len() {
        return Err(Error::Truncated);
    }
    let kind: &[u8; 4] = data[pos + 4..pos + 8]
        .try_into()
        .map_err(|_| Error::Truncated)?;
    let payload = &data[pos + 8..pos + 8 + len];
    let stored_crc = be32(data, pos + 8 + len);
    let crc_data = &data[pos + 4..pos + 8 + len];
    if crc32(crc_data) != stored_crc {
        return Err(Error::CrcMismatch);
    }
    Ok((kind, payload, end))
}

/// Decodes a PNG file into 8-bit RGBA pixels.
pub fn decode(data: &[u8]) -> Result<Image, Error> {
    if data.get(..8) != Some(&SIGNATURE[..]) {
        return Err(Error::BadSignature);
    }
    let mut pos = 8usize;
    let mut ihdr: Option<Header> = None;
    let mut palette: Option<&[u8]> = None;
    let mut trns: Option<&[u8]> = None;
    let mut zlib: Vec<u8> = Vec::new();
    let mut idat_started = false;
    let mut idat_done = false;
    let mut seen_iend = false;
    while pos < data.len() {
        let (kind, payload, end) = chunk_body(data, pos)?;
        if !kind.iter().all(u8::is_ascii_alphabetic) {
            return Err(Error::BadChunk);
        }
        if ihdr.is_none() && kind != b"IHDR" {
            return Err(Error::MissingIhdr);
        }
        if idat_started && kind != b"IDAT" {
            idat_done = true;
        }
        match kind {
            b"IHDR" => {
                if ihdr.is_some() {
                    return Err(Error::DuplicateIhdr);
                }
                if idat_started {
                    return Err(Error::BadOrder);
                }
                ihdr = Some(parse_ihdr(payload)?);
            }
            b"PLTE" => {
                let h = ihdr.ok_or(Error::MissingIhdr)?;
                if idat_started {
                    return Err(Error::BadOrder);
                }
                if palette.is_some() || matches!(h.color_type, 4 | 6) {
                    return Err(Error::BadPalette);
                }
                if payload.is_empty() || payload.len() % 3 != 0 || payload.len() > 768 {
                    return Err(Error::BadPalette);
                }
                if h.color_type == 3 && payload.len() / 3 > (1usize << h.bit_depth) {
                    return Err(Error::BadPalette);
                }
                palette = Some(payload);
            }
            b"tRNS" => {
                let h = ihdr.ok_or(Error::MissingIhdr)?;
                if idat_started || trns.is_some() {
                    return Err(Error::BadTransparency);
                }
                match h.color_type {
                    0 => {
                        if payload.len() != 2 {
                            return Err(Error::BadTransparency);
                        }
                    }
                    2 => {
                        if payload.len() != 6 {
                            return Err(Error::BadTransparency);
                        }
                    }
                    3 => {
                        let pal = palette.ok_or(Error::MissingPalette)?;
                        if payload.is_empty() || payload.len() > pal.len() / 3 {
                            return Err(Error::BadTransparency);
                        }
                    }
                    _ => return Err(Error::BadTransparency),
                }
                trns = Some(payload);
            }
            b"IDAT" => {
                if idat_done {
                    return Err(Error::BadOrder);
                }
                if !idat_started {
                    let h = ihdr.ok_or(Error::MissingIhdr)?;
                    if h.color_type == 3 && palette.is_none() {
                        return Err(Error::MissingPalette);
                    }
                    idat_started = true;
                }
                let new_len = zlib
                    .len()
                    .checked_add(payload.len())
                    .ok_or(Error::TooLarge)?;
                if new_len > MAX_PIXELS as usize * 4 {
                    return Err(Error::TooLarge);
                }
                zlib.try_reserve(payload.len())
                    .map_err(|_| Error::OutOfMemory)?;
                zlib.extend_from_slice(payload);
            }
            b"IEND" => {
                if !payload.is_empty() {
                    return Err(Error::BadChunk);
                }
                seen_iend = true;
                pos = end;
                break;
            }
            other => {
                if other[0] & 0x20 == 0 {
                    return Err(Error::UnknownCriticalChunk);
                }
            }
        }
        pos = end;
    }
    if !seen_iend {
        return Err(Error::MissingIend);
    }
    if pos != data.len() {
        return Err(Error::TrailingData);
    }
    let h = ihdr.ok_or(Error::MissingIhdr)?;
    if !idat_started || zlib.is_empty() {
        return Err(Error::MissingIdat);
    }
    if h.color_type == 3 && palette.is_none() {
        return Err(Error::MissingPalette);
    }
    let expected = expected_raw_size(&h)?;
    let raw = decode_zlib(&zlib, expected)?;
    if raw.len() != expected {
        return Err(Error::DataSize);
    }
    let info = Info {
        width: h.width,
        bit_depth: h.bit_depth,
        color_type: h.color_type,
        palette: palette.unwrap_or(&[]),
        trns,
    };
    let total = (h.width as usize)
        .checked_mul(h.height as usize)
        .ok_or(Error::TooLarge)?;
    let mut pixels: Vec<Rgba> = Vec::new();
    pixels
        .try_reserve_exact(total)
        .map_err(|_| Error::OutOfMemory)?;
    pixels.resize(total, Rgba::new(0, 0, 0, 0));
    let mut offset = 0usize;
    let passes: &[(u32, u32, u32, u32)] = if h.interlace == 0 {
        &[(0, 0, 1, 1)]
    } else {
        &PASSES
    };
    for &pass in passes {
        let (pw, ph) = pass_size(h.width, h.height, pass);
        if pw == 0 || ph == 0 {
            continue;
        }
        decode_pass(
            &raw,
            &mut offset,
            &info,
            pass,
            pw as usize,
            ph as usize,
            &mut pixels,
        )?;
    }
    if offset != raw.len() {
        return Err(Error::DataSize);
    }
    Ok(Image {
        width: h.width,
        height: h.height,
        pixels,
    })
}
