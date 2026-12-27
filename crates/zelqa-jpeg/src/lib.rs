// SPDX-License-Identifier: Apache-2.0
//! A small, defensive JPEG decoder.
//!
//! Supports baseline (SOF0, one interleaved scan) and progressive (SOF2, any
//! number of scans up to [`MAX_SCANS`]) 8-bit Huffman images with one
//! (grayscale) or three (YCbCr) components, 4:4:4, 4:2:2 and 4:2:0 sampling,
//! 8-bit quantisation tables, restart intervals (DRI/RSTm) and byte stuffing.
//! Out-of-range sampling factors, other kinds of frames and 12-bit precision
//! are rejected with a named [`Error`]. Every offset and
//! table is bounds checked; hostile input never panics (fuzzed in the tests).
//!
//! The inverse DCT is integer only (Q13 cosine basis, two separable passes
//! in 64-bit), so the host and the guest decode to the same pixels.

#![no_std]

extern crate alloc;

#[cfg(test)]
extern crate std;

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

#[cfg(test)]
mod tests;

/// Largest accepted image side, in pixels.
pub const MAX_DIMENSION: u32 = 4096;
/// Largest accepted image size, in pixels.
pub const MAX_PIXELS: u64 = 4_194_304;

/// The largest picture [`decode_within`] makes smaller, in pixels and along a side.
pub const MAX_SOURCE_PIXELS: u64 = 16_777_216;
pub const MAX_SOURCE_SIDE: u32 = 8192;

/// How many times smaller, along each side, a picture of `width` by `height` is made
/// to have at most `most` pixels: 1, 2 or 4; `None` when that is not enough.
pub fn shrink_for(width: u32, height: u32, most: u64) -> Option<u32> {
    if width > MAX_SOURCE_SIDE
        || height > MAX_SOURCE_SIDE
        || u64::from(width) * u64::from(height) > MAX_SOURCE_PIXELS
    {
        return None;
    }
    [1, 2, 4].into_iter().find(|&by| {
        let (w, h) = (width.div_ceil(by), height.div_ceil(by));
        w <= MAX_DIMENSION && h <= MAX_DIMENSION && u64::from(w) * u64::from(h) <= most
    })
}

/// The most scans a progressive image may have: each takes work for the whole of it.
pub const MAX_SCANS: u32 = 64;

/// Zigzag index -> natural (row * 8 + col) index.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Q13 IDCT basis: `T[u][x] = round(c(u) / 2 * cos((2x + 1) u pi / 16) * 8192)`.
const IDCT_Q13: [[i32; 8]; 8] = [
    [2896, 2896, 2896, 2896, 2896, 2896, 2896, 2896],
    [4017, 3406, 2276, 799, -799, -2276, -3406, -4017],
    [3784, 1567, -1567, -3784, -3784, -1567, 1567, 3784],
    [3406, -799, -4017, -2276, 2276, 4017, 799, -3406],
    [2896, -2896, -2896, 2896, 2896, -2896, -2896, 2896],
    [2276, -4017, 799, 3406, -3406, -799, 4017, -2276],
    [1567, -3784, 3784, -1567, -1567, 3784, -3784, 1567],
    [799, -2276, 3406, -4017, 4017, -3406, 2276, -799],
];

/// One decoded pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A decoded image in row-major RGB order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Rgb>,
}

impl Image {
    /// Pixel at `(x, y)`, or `None` when outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<Rgb> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.pixels.get((y * self.width + x) as usize).copied()
    }

    /// FNV-1a 32-bit checksum over the width, height and RGB bytes. The
    /// kernel's `media` test compares this value with the host decode.
    pub fn checksum(&self) -> u32 {
        let mut hash: u32 = 0x811c_9dc5;
        let mut feed = |byte: u8| {
            hash ^= u32::from(byte);
            hash = hash.wrapping_mul(0x0100_0193);
        };
        for byte in self.width.to_le_bytes() {
            feed(byte);
        }
        for byte in self.height.to_le_bytes() {
            feed(byte);
        }
        for pixel in &self.pixels {
            feed(pixel.r);
            feed(pixel.g);
            feed(pixel.b);
        }
        hash
    }
}

/// Decoder failure. Every variant names a specific rejected input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The input ended inside a marker, segment or entropy-coded block.
    Truncated,
    /// A marker byte, fill byte or segment length is malformed.
    BadMarker,
    /// The stream does not start with SOI.
    MissingSoi,
    /// A frame type other than baseline or progressive was found.
    UnsupportedFrame,
    /// The frame precision is not 8 bits.
    UnsupportedPrecision,
    /// The frame header has zero or too many components or duplicate ids.
    BadFrame,
    /// Width, height or pixel count exceeds the accepted limit.
    TooLarge,
    /// A quantisation table is malformed or 16-bit.
    BadQuantTable,
    /// A Huffman table is malformed or over-subscribed.
    BadHuffmanTable,
    /// A scan header is invalid or not a baseline interleaved scan.
    BadScan,
    /// A second scan of a baseline image, too many scans, or one that makes no sense.
    UnsupportedScan,
    /// A scan component names a component id absent from the frame.
    UnknownComponent,
    /// A referenced quantisation or Huffman table was not defined.
    MissingTable,
    /// The entropy-coded data contains an invalid code, run or category.
    BadEntropy,
    /// A restart marker is missing, out of order or malformed.
    BadRestart,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Truncated => "truncated JPEG data",
            Self::BadMarker => "malformed JPEG marker or segment",
            Self::MissingSoi => "JPEG stream does not start with SOI",
            Self::UnsupportedFrame => "only baseline and progressive frames are supported",
            Self::UnsupportedPrecision => "only 8-bit precision is supported",
            Self::BadFrame => "invalid JPEG frame header",
            Self::TooLarge => "JPEG image exceeds the decoder limits",
            Self::BadQuantTable => "invalid JPEG quantisation table",
            Self::BadHuffmanTable => "invalid JPEG Huffman table",
            Self::BadScan => "invalid JPEG scan header",
            Self::UnsupportedScan => "a scan of an unsupported kind, or too many scans",
            Self::UnknownComponent => "scan references an unknown component",
            Self::MissingTable => "quantisation or Huffman table is not defined",
            Self::BadEntropy => "invalid entropy-coded JPEG data",
            Self::BadRestart => "missing or out-of-order restart marker",
        };
        f.write_str(text)
    }
}

#[derive(Debug)]
struct Huffman {
    counts: [u16; 16],
    first_code: [i32; 16],
    offsets: [u16; 16],
    values: Vec<u8>,
}

impl Huffman {
    fn parse(body: &[u8]) -> Result<(usize, Self), Error> {
        if body.len() < 17 {
            return Err(Error::BadHuffmanTable);
        }
        let class = body[0] >> 4;
        let id = body[0] & 0x0f;
        if class > 1 || id > 3 {
            return Err(Error::BadHuffmanTable);
        }
        let mut counts = [0u16; 16];
        let mut total = 0usize;
        for (i, count) in counts.iter_mut().enumerate() {
            *count = u16::from(body[1 + i]);
            total += usize::from(*count);
        }
        if total > 256 || body.len() < 17 + total {
            return Err(Error::BadHuffmanTable);
        }
        // Build canonical codes and reject over-subscribed tables or tables
        // that would need the all-ones code.
        let mut first_code = [0i32; 16];
        let mut offsets = [0u16; 16];
        let mut code = 0i32;
        let mut offset = 0u16;
        for len in 0..16 {
            first_code[len] = code;
            offsets[len] = offset;
            let count = i32::from(counts[len]);
            let limit = (1i32 << (len + 1)) - 1;
            if code + count > limit {
                return Err(Error::BadHuffmanTable);
            }
            code += count;
            offset += counts[len];
            code <<= 1;
        }
        let table = Self {
            counts,
            first_code,
            offsets,
            values: body[17..17 + total].to_vec(),
        };
        Ok((usize::from(class) * 4 + usize::from(id), table))
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u8, Error> {
        let mut code = 0i32;
        for len in 0..16 {
            code = (code << 1) | reader.next_bit()? as i32;
            let count = i32::from(self.counts[len]);
            if count != 0 {
                let first = self.first_code[len];
                if code >= first && code < first + count {
                    let index = usize::from(self.offsets[len]) + (code - first) as usize;
                    return Ok(self.values[index]);
                }
            }
        }
        Err(Error::BadEntropy)
    }
}

#[derive(Debug)]
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u8,
    bits: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos,
            buf: 0,
            bits: 0,
        }
    }

    fn fill(&mut self) -> Result<(), Error> {
        let byte = *self.data.get(self.pos).ok_or(Error::Truncated)?;
        self.pos += 1;
        let byte = if byte == 0xff {
            let next = *self.data.get(self.pos).ok_or(Error::Truncated)?;
            if next != 0x00 {
                return Err(Error::BadEntropy);
            }
            self.pos += 1;
            0xff
        } else {
            byte
        };
        self.buf = byte;
        self.bits = 8;
        Ok(())
    }

    fn next_bit(&mut self) -> Result<u32, Error> {
        if self.bits == 0 {
            self.fill()?;
        }
        self.bits -= 1;
        Ok(u32::from((self.buf >> self.bits) & 1))
    }

    /// Reads `s` bits and sign-extends them as JPEG's magnitude representation.
    fn receive(&mut self, s: u32) -> Result<i32, Error> {
        if s == 0 {
            return Ok(0);
        }
        if s > 16 {
            return Err(Error::BadEntropy);
        }
        let mut value = 0i32;
        for _ in 0..s {
            value = (value << 1) | self.next_bit()? as i32;
        }
        if value < (1 << (s - 1)) {
            value -= (1 << s) - 1;
        }
        Ok(value)
    }

    /// Discards padding bits and consumes the expected RSTm marker.
    fn restart(&mut self, expected: u8) -> Result<(), Error> {
        self.bits = 0;
        let mut pos = self.pos;
        if self.data.get(pos).copied() != Some(0xff) {
            return Err(Error::BadRestart);
        }
        pos += 1;
        while self.data.get(pos).copied() == Some(0xff) {
            pos += 1;
        }
        let marker = self.data.get(pos).copied().ok_or(Error::Truncated)?;
        if marker != expected {
            return Err(Error::BadRestart);
        }
        self.pos = pos + 1;
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    dc_table: usize,
    ac_table: usize,
    blocks_x: usize,
    blocks_y: usize,
    stride: usize,
    plane: Vec<u8>,
    pred: i32,
    /// The blocks a scan of this component alone goes through, across and down.
    alone: (usize, usize),
    /// The coefficients of all blocks of a progressive image, in zigzag order.
    coefs: Vec<i16>,
}

/// Decodes one JPEG image into RGB pixels.
pub fn decode(bytes: &[u8]) -> Result<Image, Error> {
    decoded(bytes, None)
}

/// As [`decode`], but a picture of more than `most` pixels, or too large for
/// [`decode`], is made a half or a quarter as wide and high, without ever being held
/// in its full size.
pub fn decode_within(bytes: &[u8], most: u64) -> Result<Image, Error> {
    decoded(bytes, Some(most.min(MAX_PIXELS)))
}

fn decoded(bytes: &[u8], most: Option<u64>) -> Result<Image, Error> {
    if bytes.len() < 2 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return Err(Error::MissingSoi);
    }
    let mut pos = 2usize;
    let mut quant: [Option<[u16; 64]>; 4] = [None; 4];
    let mut dc_tables: [Option<Huffman>; 4] = [None, None, None, None];
    let mut ac_tables: [Option<Huffman>; 4] = [None, None, None, None];
    let mut frame: Option<(u32, u32, Vec<Component>)> = None;
    let mut restart_interval: u32 = 0;
    let mut seen_scan = false;
    let mut progressive = false;
    let mut scans = 0u32;
    // How many times smaller the picture is made.
    let mut by = 1usize;

    loop {
        // Every segment starts with 0xFF followed by the marker code; fill
        // bytes (extra 0xFF) are allowed.
        let byte = *bytes.get(pos).ok_or(Error::Truncated)?;
        if byte != 0xff {
            return Err(Error::BadMarker);
        }
        while *bytes.get(pos).ok_or(Error::Truncated)? == 0xff {
            pos += 1;
        }
        let marker = *bytes.get(pos).ok_or(Error::Truncated)?;
        pos += 1;
        match marker {
            0x00 => return Err(Error::BadMarker),
            0xd9 => {
                if !seen_scan {
                    return Err(Error::BadMarker);
                }
                let (width, height, mut comps) = frame.ok_or(Error::BadMarker)?;
                if progressive {
                    for comp in &mut comps {
                        transform(comp, &quant, by)?;
                    }
                }
                return finish(width, height, comps, by);
            }
            0xd8 => return Err(Error::BadMarker),
            0x01 => continue, // TEM has no payload
            0xd0..=0xd7 => return Err(Error::BadMarker),
            0xe0..=0xef | 0xfe => {
                // APPn and COM: skip their payload.
                let len = segment_len(bytes, pos)?;
                pos += 2 + len;
                continue;
            }
            0xdb => {
                let len = segment_len(bytes, pos)?;
                parse_dqt(&bytes[pos + 2..pos + 2 + len], &mut quant)?;
                pos += 2 + len;
            }
            0xc4 => {
                let len = segment_len(bytes, pos)?;
                let body = &bytes[pos + 2..pos + 2 + len];
                parse_dht(body, &mut dc_tables, &mut ac_tables)?;
                pos += 2 + len;
            }
            0xdd => {
                let len = segment_len(bytes, pos)?;
                if len != 2 {
                    return Err(Error::BadMarker);
                }
                restart_interval = u32::from(u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]));
                pos += 2 + len;
            }
            0xc0 | 0xc2 => {
                if frame.is_some() {
                    return Err(Error::BadFrame);
                }
                let len = segment_len(bytes, pos)?;
                progressive = marker == 0xc2;
                let (width, height, comps) = parse_sof(&bytes[pos + 2..pos + 2 + len])?;
                by = match most {
                    Some(most) => shrink_for(width, height, most).ok_or(Error::TooLarge)? as usize,
                    None if width > MAX_DIMENSION
                        || height > MAX_DIMENSION
                        || u64::from(width) * u64::from(height) > MAX_PIXELS =>
                    {
                        return Err(Error::TooLarge);
                    }
                    None => 1,
                };
                frame = Some((width, height, comps));
                pos += 2 + len;
            }
            0xc1 | 0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                return Err(Error::UnsupportedFrame);
            }
            0xda if progressive => {
                let len = segment_len(bytes, pos)?;
                let (width, height, comps) = frame.as_mut().ok_or(Error::BadScan)?;
                if scans == 0 {
                    allocate(*width, *height, comps, true, by)?;
                }
                scans += 1;
                if scans > MAX_SCANS {
                    return Err(Error::UnsupportedScan);
                }
                let scan = parse_scan(&bytes[pos + 2..pos + 2 + len], comps)?;
                pos += 2 + len;
                let mut reader = BitReader::new(bytes, pos);
                progress(
                    &mut reader,
                    comps,
                    &scan,
                    (*width, *height),
                    restart_interval,
                    &dc_tables,
                    &ac_tables,
                )?;
                pos = reader.pos;
                seen_scan = true;
            }
            0xda => {
                if seen_scan {
                    return Err(Error::UnsupportedScan);
                }
                let len = segment_len(bytes, pos)?;
                let (width, height, comps) = frame.take().ok_or(Error::BadScan)?;
                let mut comps = comps;
                parse_sos(&bytes[pos + 2..pos + 2 + len], &mut comps)?;
                pos += 2 + len;
                let (mcus_x, mcus_y) = allocate(width, height, &mut comps, false, by)?;
                let mut reader = BitReader::new(bytes, pos);
                decode_scan(
                    &mut reader,
                    &mut comps,
                    mcus_x,
                    mcus_y,
                    restart_interval,
                    by,
                    &quant,
                    &dc_tables,
                    &ac_tables,
                )?;
                pos = reader.pos;
                seen_scan = true;
                // Put the components back in the frame slot for `finish`.
                frame = Some((width, height, comps));
            }
            _ => return Err(Error::BadMarker),
        }
    }
}

/// Makes room for the padded blocks of each component, and says how many units of
/// all of them there are across and down.
fn allocate(
    width: u32,
    height: u32,
    comps: &mut [Component],
    progressive: bool,
    by: usize,
) -> Result<(usize, usize), Error> {
    let max_h = comps.iter().map(|c| c.h).max().unwrap_or(1);
    let max_v = comps.iter().map(|c| c.v).max().unwrap_or(1);
    let mcus_x = width.div_ceil((8 * max_h) as u32) as usize;
    let mcus_y = height.div_ceil((8 * max_v) as u32) as usize;
    for comp in comps {
        comp.blocks_x = mcus_x * comp.h;
        comp.blocks_y = mcus_y * comp.v;
        comp.stride = comp.blocks_x * (8 / by);
        let whole = comp
            .blocks_x
            .checked_mul(comp.blocks_y * 64)
            .ok_or(Error::TooLarge)?;
        if whole > (MAX_SOURCE_PIXELS as usize) * 2 {
            return Err(Error::TooLarge);
        }
        comp.plane = vec![0u8; whole / (by * by)];
        let own =
            |side: u32, part: usize, most: usize| (side as usize * part).div_ceil(most).div_ceil(8);
        comp.alone = (own(width, comp.h, max_h), own(height, comp.v, max_v));
        if progressive {
            comp.coefs = vec![0i16; whole];
        }
    }
    Ok((mcus_x, mcus_y))
}

/// One scan of a progressive image: which components, which of the coefficients, and
/// which of their bits.
#[derive(Debug)]
struct Scan {
    comps: Vec<usize>,
    from: usize,
    to: usize,
    /// The lowest bit sent before, 0 in the first scan of these coefficients.
    before: u8,
    low: u8,
}

fn parse_scan(body: &[u8], comps: &mut [Component]) -> Result<Scan, Error> {
    let count = usize::from(*body.first().ok_or(Error::BadScan)?);
    if count == 0 || count > comps.len() || body.len() != 1 + count * 2 + 3 {
        return Err(Error::BadScan);
    }
    let mut taken = Vec::with_capacity(count);
    for i in 0..count {
        let id = body[1 + i * 2];
        let selectors = body[2 + i * 2];
        let dc = usize::from(selectors >> 4);
        let ac = usize::from(selectors & 0x0f);
        if dc > 3 || ac > 3 {
            return Err(Error::BadScan);
        }
        let at = comps
            .iter()
            .position(|c| c.id == id)
            .ok_or(Error::UnknownComponent)?;
        if taken.contains(&at) {
            return Err(Error::BadScan);
        }
        comps[at].dc_table = dc;
        comps[at].ac_table = ac;
        taken.push(at);
    }
    let tail = &body[1 + count * 2..];
    let (from, to) = (usize::from(tail[0]), usize::from(tail[1]));
    let (before, low) = (tail[2] >> 4, tail[2] & 0x0f);
    // The first coefficient of a block comes by itself; the others for one component
    // at a time.
    let first = from == 0 && to == 0;
    let others = from > 0 && from <= to && to < 64 && count == 1;
    if !(first || others) || low > 13 || (before != 0 && before != low + 1) {
        return Err(Error::UnsupportedScan);
    }
    Ok(Scan {
        comps: taken,
        from,
        to,
        before,
        low,
    })
}

#[allow(clippy::too_many_arguments)]
fn progress(
    reader: &mut BitReader<'_>,
    comps: &mut [Component],
    scan: &Scan,
    (width, height): (u32, u32),
    restart_interval: u32,
    dc_tables: &[Option<Huffman>; 4],
    ac_tables: &[Option<Huffman>; 4],
) -> Result<(), Error> {
    // With one component a unit is one of its blocks; with several it is that many of
    // each as their sampling says.
    let alone = scan.comps.len() == 1;
    let max_h = comps.iter().map(|c| c.h).max().unwrap_or(1);
    let max_v = comps.iter().map(|c| c.v).max().unwrap_or(1);
    let (across, down) = match alone {
        true => comps[scan.comps[0]].alone,
        false => (
            width.div_ceil((8 * max_h) as u32) as usize,
            height.div_ceil((8 * max_v) as u32) as usize,
        ),
    };
    for comp in comps.iter_mut() {
        comp.pred = 0;
    }
    let mut run = 0u32;
    let mut rst_index = 0u8;
    let mut in_interval = 0u32;
    for my in 0..down {
        for mx in 0..across {
            if restart_interval != 0 && in_interval == restart_interval {
                reader.restart(0xd0 + (rst_index & 7))?;
                rst_index = rst_index.wrapping_add(1);
                in_interval = 0;
                run = 0;
                for comp in comps.iter_mut() {
                    comp.pred = 0;
                }
            }
            for &c in &scan.comps {
                let comp = &mut comps[c];
                let (h, v) = if alone { (1, 1) } else { (comp.h, comp.v) };
                for vv in 0..v {
                    for hh in 0..h {
                        let at = ((my * v + vv) * comp.blocks_x + mx * h + hh) * 64;
                        let mut block = [0i16; 64];
                        block.copy_from_slice(&comp.coefs[at..at + 64]);
                        if scan.from == 0 {
                            first_coefficient(reader, comp, &mut block, scan, dc_tables)?;
                        } else {
                            let table = ac_tables[comp.ac_table]
                                .as_ref()
                                .ok_or(Error::MissingTable)?;
                            match scan.before {
                                0 => band(reader, table, &mut block, scan, &mut run)?,
                                _ => refine(reader, table, &mut block, scan, &mut run)?,
                            }
                        }
                        comp.coefs[at..at + 64].copy_from_slice(&block);
                    }
                }
            }
            in_interval += 1;
        }
    }
    Ok(())
}

fn first_coefficient(
    reader: &mut BitReader<'_>,
    comp: &mut Component,
    block: &mut [i16; 64],
    scan: &Scan,
    dc_tables: &[Option<Huffman>; 4],
) -> Result<(), Error> {
    if scan.before != 0 {
        if reader.next_bit()? != 0 {
            block[0] |= 1 << scan.low;
        }
        return Ok(());
    }
    let table = dc_tables[comp.dc_table]
        .as_ref()
        .ok_or(Error::MissingTable)?;
    let category = table.decode(reader)?;
    if category > 11 {
        return Err(Error::BadEntropy);
    }
    let diff = reader.receive(u32::from(category))?;
    comp.pred = comp.pred.checked_add(diff).ok_or(Error::BadEntropy)?;
    block[0] = shifted(comp.pred, scan.low)?;
    Ok(())
}

fn shifted(value: i32, low: u8) -> Result<i16, Error> {
    i16::try_from(i64::from(value) << low).map_err(|_| Error::BadEntropy)
}

/// How many blocks, this one counted, end here (ITU T.81, G.1.2.2).
fn blocks_done(reader: &mut BitReader<'_>, zeros: u8) -> Result<u32, Error> {
    let mut more = 0u32;
    for _ in 0..zeros {
        more = (more << 1) | reader.next_bit()?;
    }
    Ok((1u32 << zeros) + more)
}

/// The first bits of a band of coefficients of a block.
fn band(
    reader: &mut BitReader<'_>,
    table: &Huffman,
    block: &mut [i16; 64],
    scan: &Scan,
    run: &mut u32,
) -> Result<(), Error> {
    if *run > 0 {
        *run -= 1;
        return Ok(());
    }
    let mut k = scan.from;
    while k <= scan.to {
        let symbol = table.decode(reader)?;
        let (zeros, size) = (symbol >> 4, symbol & 0x0f);
        if size == 0 {
            if zeros < 15 {
                *run = blocks_done(reader, zeros)? - 1;
                break;
            }
            k += 16;
            continue;
        }
        k += usize::from(zeros);
        if size > 10 || k > scan.to {
            return Err(Error::BadEntropy);
        }
        block[k] = shifted(reader.receive(u32::from(size))?, scan.low)?;
        k += 1;
    }
    Ok(())
}

/// One more bit of the coefficients of a band that are there, and those that are new
/// (ITU T.81, G.1.2.3).
fn refine(
    reader: &mut BitReader<'_>,
    table: &Huffman,
    block: &mut [i16; 64],
    scan: &Scan,
    run: &mut u32,
) -> Result<(), Error> {
    let bit = 1i16 << scan.low;
    let better = |reader: &mut BitReader<'_>, value: &mut i16| -> Result<(), Error> {
        if reader.next_bit()? != 0 && value.unsigned_abs() & bit.unsigned_abs() == 0 {
            *value = value.saturating_add(if *value > 0 { bit } else { -bit });
        }
        Ok(())
    };
    let mut k = scan.from;
    if *run == 0 {
        while k <= scan.to {
            let symbol = table.decode(reader)?;
            let (mut zeros, size) = (symbol >> 4, symbol & 0x0f);
            let new = match size {
                0 => {
                    if zeros < 15 {
                        *run = blocks_done(reader, zeros)?;
                        break;
                    }
                    0
                }
                1 => {
                    if reader.next_bit()? != 0 {
                        bit
                    } else {
                        -bit
                    }
                }
                _ => return Err(Error::BadEntropy),
            };
            // Past as many empty places as said, bettering those passed on the way.
            while k <= scan.to {
                if block[k] != 0 {
                    better(reader, &mut block[k])?;
                } else if zeros == 0 {
                    break;
                } else {
                    zeros -= 1;
                }
                k += 1;
            }
            if new != 0 {
                if k > scan.to {
                    return Err(Error::BadEntropy);
                }
                block[k] = new;
            }
            k += 1;
        }
    }
    if *run > 0 {
        while k <= scan.to {
            if block[k] != 0 {
                better(reader, &mut block[k])?;
            }
            k += 1;
        }
        *run -= 1;
    }
    Ok(())
}

/// Makes the pixels of a component of its coefficients, once all scans have come.
fn transform(comp: &mut Component, quant: &[Option<[u16; 64]>; 4], by: usize) -> Result<(), Error> {
    let q = quant[comp.tq].as_ref().ok_or(Error::MissingTable)?;
    for down in 0..comp.blocks_y {
        for across in 0..comp.blocks_x {
            let at = (down * comp.blocks_x + across) * 64;
            let mut coefs = [0i32; 64];
            for (to, from) in coefs.iter_mut().zip(&comp.coefs[at..at + 64]) {
                *to = i32::from(*from);
            }
            let block = idct(&coefs, q);
            store(comp, &block, (across, down), by);
        }
    }
    comp.coefs = Vec::new();
    Ok(())
}

/// Puts a block of pixels in its place in the plane, each `by` by `by` of them as one.
fn store(comp: &mut Component, block: &[u8; 64], (across, down): (usize, usize), by: usize) {
    let side = 8 / by;
    for y in 0..side {
        let row = (down * side + y) * comp.stride + across * side;
        for x in 0..side {
            let mut sum = 0u32;
            for part in 0..by {
                let at = (y * by + part) * 8 + x * by;
                sum += block[at..at + by]
                    .iter()
                    .map(|&p| u32::from(p))
                    .sum::<u32>();
            }
            let count = (by * by) as u32;
            comp.plane[row + x] = ((sum + count / 2) / count) as u8;
        }
    }
}

fn segment_len(bytes: &[u8], pos: usize) -> Result<usize, Error> {
    let hi = *bytes.get(pos).ok_or(Error::Truncated)?;
    let lo = *bytes.get(pos + 1).ok_or(Error::Truncated)?;
    let len = usize::from(u16::from_be_bytes([hi, lo]));
    if len < 2 {
        return Err(Error::BadMarker);
    }
    let payload = len - 2;
    if pos + 2 + payload > bytes.len() {
        return Err(Error::Truncated);
    }
    Ok(payload)
}

fn parse_dqt(body: &[u8], quant: &mut [Option<[u16; 64]>; 4]) -> Result<(), Error> {
    let mut at = 0usize;
    if body.is_empty() {
        return Err(Error::BadQuantTable);
    }
    while at < body.len() {
        let info = body[at];
        at += 1;
        let precision = info >> 4;
        let id = usize::from(info & 0x0f);
        if precision != 0 || id > 3 {
            return Err(Error::BadQuantTable);
        }
        if at + 64 > body.len() {
            return Err(Error::BadQuantTable);
        }
        let mut table = [0u16; 64];
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = u16::from(body[at + i]);
        }
        quant[id] = Some(table);
        at += 64;
    }
    Ok(())
}

fn parse_dht(
    body: &[u8],
    dc_tables: &mut [Option<Huffman>; 4],
    ac_tables: &mut [Option<Huffman>; 4],
) -> Result<(), Error> {
    let mut at = 0usize;
    if body.is_empty() {
        return Err(Error::BadHuffmanTable);
    }
    while at < body.len() {
        let (index, table) = Huffman::parse(&body[at..])?;
        let total = table.values.len();
        let class = index / 4;
        let id = index % 4;
        if class == 0 {
            dc_tables[id] = Some(table);
        } else {
            ac_tables[id] = Some(table);
        }
        at += 17 + total;
    }
    Ok(())
}

fn parse_sof(body: &[u8]) -> Result<(u32, u32, Vec<Component>), Error> {
    if body.len() < 6 {
        return Err(Error::BadFrame);
    }
    if body[0] != 8 {
        return Err(Error::UnsupportedPrecision);
    }
    let height = u32::from(u16::from_be_bytes([body[1], body[2]]));
    let width = u32::from(u16::from_be_bytes([body[3], body[4]]));
    let count = usize::from(body[5]);
    if !(count == 1 || count == 3) || body.len() != 6 + count * 3 {
        return Err(Error::BadFrame);
    }
    if width == 0 || height == 0 {
        return Err(Error::BadFrame);
    }
    let mut comps = Vec::with_capacity(count);
    for i in 0..count {
        let at = 6 + i * 3;
        let id = body[at];
        let h = usize::from(body[at + 1] >> 4);
        let v = usize::from(body[at + 1] & 0x0f);
        let tq = usize::from(body[at + 2]);
        if !(1..=2).contains(&h) || !(1..=2).contains(&v) || tq > 3 {
            return Err(Error::BadFrame);
        }
        if comps.iter().any(|c: &Component| c.id == id) {
            return Err(Error::BadFrame);
        }
        comps.push(Component {
            id,
            h,
            v,
            tq,
            dc_table: 0,
            ac_table: 0,
            blocks_x: 0,
            blocks_y: 0,
            stride: 0,
            plane: Vec::new(),
            pred: 0,
            alone: (0, 0),
            coefs: Vec::new(),
        });
    }
    // Chroma components must not be sampled more densely than luma.
    if count == 3 {
        let (y_h, y_v) = (comps[0].h, comps[0].v);
        if comps[1].h > y_h || comps[1].v > y_v || comps[2].h > y_h || comps[2].v > y_v {
            return Err(Error::BadFrame);
        }
    }
    Ok((width, height, comps))
}

fn parse_sos(body: &[u8], comps: &mut [Component]) -> Result<(), Error> {
    if body.len() < 6 {
        return Err(Error::BadScan);
    }
    let count = usize::from(body[0]);
    if count != comps.len() || body.len() != 1 + count * 2 + 3 {
        return Err(Error::BadScan);
    }
    for i in 0..count {
        let id = body[1 + i * 2];
        let selectors = body[2 + i * 2];
        let dc = usize::from(selectors >> 4);
        let ac = usize::from(selectors & 0x0f);
        if dc > 3 || ac > 3 {
            return Err(Error::BadScan);
        }
        let comp = comps
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or(Error::UnknownComponent)?;
        comp.dc_table = dc;
        comp.ac_table = ac;
    }
    let tail = 1 + count * 2;
    // Baseline interleaved scan: spectral selection 0..=63, no successive
    // approximation.
    if body[tail] != 0 || body[tail + 1] != 63 || body[tail + 2] != 0 {
        return Err(Error::UnsupportedScan);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn decode_scan(
    reader: &mut BitReader<'_>,
    comps: &mut [Component],
    mcus_x: usize,
    mcus_y: usize,
    restart_interval: u32,
    by: usize,
    quant: &[Option<[u16; 64]>; 4],
    dc_tables: &[Option<Huffman>; 4],
    ac_tables: &[Option<Huffman>; 4],
) -> Result<(), Error> {
    let mut rst_index = 0u8;
    let mut mcu_in_interval = 0u32;
    for my in 0..mcus_y {
        for mx in 0..mcus_x {
            if restart_interval != 0 && mcu_in_interval == restart_interval {
                reader.restart(0xd0 + (rst_index & 7))?;
                rst_index = rst_index.wrapping_add(1);
                mcu_in_interval = 0;
                for comp in comps.iter_mut() {
                    comp.pred = 0;
                }
            }
            for comp in comps.iter_mut() {
                let q = quant[comp.tq].as_ref().ok_or(Error::MissingTable)?;
                let dc = dc_tables[comp.dc_table]
                    .as_ref()
                    .ok_or(Error::MissingTable)?;
                let ac = ac_tables[comp.ac_table]
                    .as_ref()
                    .ok_or(Error::MissingTable)?;
                for vv in 0..comp.v {
                    for hh in 0..comp.h {
                        let block = decode_block(reader, comp, q, dc, ac)?;
                        store(comp, &block, (mx * comp.h + hh, my * comp.v + vv), by);
                    }
                }
            }
            mcu_in_interval += 1;
        }
    }
    // A final restart interval needs no marker after the last MCU.
    Ok(())
}

fn decode_block(
    reader: &mut BitReader<'_>,
    comp: &mut Component,
    quant: &[u16; 64],
    dc: &Huffman,
    ac: &Huffman,
) -> Result<[u8; 64], Error> {
    let mut coefs = [0i32; 64];
    let dc_category = dc.decode(reader)?;
    if dc_category > 11 {
        return Err(Error::BadEntropy);
    }
    let diff = reader.receive(u32::from(dc_category))?;
    let pred = comp.pred.checked_add(diff).ok_or(Error::BadEntropy)?;
    if pred.abs() > (1 << 24) {
        return Err(Error::BadEntropy);
    }
    comp.pred = pred;
    coefs[0] = pred;
    let mut k = 1usize;
    while k < 64 {
        let symbol = ac.decode(reader)?;
        let run = usize::from(symbol >> 4);
        let size = u32::from(symbol & 0x0f);
        if size == 0 {
            if run == 0 {
                break; // end of block
            } else if run == 15 {
                if k + 16 > 64 {
                    return Err(Error::BadEntropy);
                }
                k += 16;
            } else {
                return Err(Error::BadEntropy);
            }
        } else {
            if size > 10 || k + run >= 64 {
                return Err(Error::BadEntropy);
            }
            k += run;
            coefs[k] = reader.receive(size)?;
            k += 1;
        }
    }
    Ok(idct(&coefs, quant))
}

/// Dequantises `coefs` (zigzag order) and applies the two-pass integer IDCT.
fn idct(coefs: &[i32; 64], quant: &[u16; 64]) -> [u8; 64] {
    // Natural-order dequantised coefficients: row = v, col = u.
    let mut natural = [[0i64; 8]; 8];
    for (zig, &value) in coefs.iter().enumerate() {
        let at = ZIGZAG[zig];
        natural[at / 8][at % 8] = i64::from(value) * i64::from(quant[zig]);
    }
    // Row pass keeps the full precision; the column pass shifts by 26 bits.
    let mut tmp = [[0i64; 8]; 8];
    for y in 0..8 {
        for x in 0..8 {
            let mut sum = 0i64;
            for u in 0..8 {
                sum += natural[y][u] * i64::from(IDCT_Q13[u][x]);
            }
            tmp[y][x] = sum;
        }
    }
    let mut out = [0u8; 64];
    for y in 0..8 {
        for x in 0..8 {
            let mut sum = 0i64;
            for v in 0..8 {
                sum += tmp[v][x] * i64::from(IDCT_Q13[v][y]);
            }
            let value = ((sum + (1 << 25)) >> 26) + 128;
            out[y * 8 + x] = value.clamp(0, 255) as u8;
        }
    }
    out
}

fn finish(width: u32, height: u32, comps: Vec<Component>, by: usize) -> Result<Image, Error> {
    let (width, height) = (width.div_ceil(by as u32), height.div_ceil(by as u32));
    let w = width as usize;
    let h = height as usize;
    let total = w.checked_mul(h).ok_or(Error::TooLarge)?;
    let mut pixels = Vec::with_capacity(total);
    if comps.len() == 1 {
        let y_plane = &comps[0];
        for y in 0..h {
            for x in 0..w {
                let value = y_plane.plane[y * y_plane.stride + x];
                pixels.push(Rgb {
                    r: value,
                    g: value,
                    b: value,
                });
            }
        }
    } else {
        let max_h = comps.iter().map(|c| c.h).max().unwrap_or(1);
        let max_v = comps.iter().map(|c| c.v).max().unwrap_or(1);
        let (y_plane, cb_plane, cr_plane) = (&comps[0], &comps[1], &comps[2]);
        for y in 0..h {
            for x in 0..w {
                let y_val = y_plane.plane
                    [(y * y_plane.v / max_v) * y_plane.stride + (x * y_plane.h / max_h)];
                let cb = cb_plane.plane
                    [(y * cb_plane.v / max_v) * cb_plane.stride + (x * cb_plane.h / max_h)];
                let cr = cr_plane.plane
                    [(y * cr_plane.v / max_v) * cr_plane.stride + (x * cr_plane.h / max_h)];
                pixels.push(ycbcr_to_rgb(y_val, cb, cr));
            }
        }
    }
    Ok(Image {
        width,
        height,
        pixels,
    })
}

fn ycbcr_to_rgb(y: u8, cb: u8, cr: u8) -> Rgb {
    let y = i32::from(y);
    let cb = i32::from(cb) - 128;
    let cr = i32::from(cr) - 128;
    let r = y + ((91881 * cr + 32768) >> 16);
    let g = y - ((22554 * cb + 46802 * cr + 32768) >> 16);
    let b = y + ((116130 * cb + 32768) >> 16);
    Rgb {
        r: r.clamp(0, 255) as u8,
        g: g.clamp(0, 255) as u8,
        b: b.clamp(0, 255) as u8,
    }
}
