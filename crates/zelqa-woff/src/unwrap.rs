// SPDX-License-Identifier: Apache-2.0
//! From the file a page names to the tables in it, whatever they are wrapped in.

use alloc::vec::Vec;

use crate::font::{Part, Point, Shape};
use crate::{Broken, Data, Stream, brotli};

/// The most a font may come to when it is unpacked.
const MOST: usize = 16 * 1024 * 1024;

/// The tables that are used, and the outlines when they came in a form of their own.
#[derive(Debug, Default)]
pub struct Tables {
    all: Vec<([u8; 4], Vec<u8>)>,
    pub shapes: Option<Vec<Shape>>,
    /// Only the widths came along, and not where each letter begins.
    pub short_widths: bool,
}

impl Tables {
    pub fn get(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        self.all.iter().find(|t| t.0 == *tag).map(|t| &t.1[..])
    }

    pub fn need(&self, tag: &[u8; 4]) -> Result<Data<'_>, Broken> {
        self.get(tag).map(Data).ok_or(Broken)
    }
}

/// The tables that anything here reads.
const USED: [&[u8; 4]; 16] = [
    b"head", b"hhea", b"hmtx", b"maxp", b"cmap", b"glyf", b"loca", b"CFF ", b"GPOS", b"GSUB",
    b"kern", b"fvar", b"avar", b"gvar", b"OS/2", b"GDEF",
];

pub fn tables(file: &[u8]) -> Result<Tables, Broken> {
    match Data(file).part(0, 4)? {
        b"wOF2" => newer(file),
        b"wOFF" => older(file),
        b"OTTO" | b"true" | [0, 1, 0, 0] => plain(file),
        _ => Err(Broken),
    }
}

fn plain(file: &[u8]) -> Result<Tables, Broken> {
    let data = Data(file);
    let mut out = Tables::default();
    for n in 0..data.at(4)? {
        let entry = Data(data.part(12 + 16 * n, 16)?);
        let tag = tag(entry)?;
        if USED.contains(&&tag) {
            let table = data.part(entry.far(8)?, entry.far(12)?)?;
            out.all.push((tag, table.to_vec()));
        }
    }
    Ok(out)
}

fn tag(entry: Data<'_>) -> Result<[u8; 4], Broken> {
    entry.part(0, 4)?.try_into().map_err(|_| Broken)
}

fn older(file: &[u8]) -> Result<Tables, Broken> {
    let data = Data(file);
    let mut out = Tables::default();
    let mut room = MOST;
    for n in 0..data.at(12)? {
        let entry = Data(data.part(44 + 20 * n, 20)?);
        let tag = tag(entry)?;
        if !USED.contains(&&tag) {
            continue;
        }
        let (packed, size) = (entry.far(8)?, entry.far(12)?);
        let table = data.part(entry.far(4)?, packed)?;
        room = room.checked_sub(size).ok_or(Broken)?;
        let table = if packed < size {
            // Two bytes of head and four of tail are zlib's.
            let inner = table.get(2..).ok_or(Broken)?;
            zelqa_png::inflate(inner, size).map_err(|_| Broken)?
        } else {
            table.to_vec()
        };
        if table.len() != size {
            return Err(Broken);
        }
        out.all.push((tag, table));
    }
    Ok(out)
}

/// The names of the tables that have a number, in its order.
const KNOWN: &[u8; 252] = b"cmapheadhheahmtxmaxpnameOS/2postcvt fpgmglyflocaprepCFF VORGEBDT\
EBLCgasphdmxkernLTSHPCLTVDMXvheavmtxBASEGDEFGPOSGSUBEBSCJSTFMATHCBDTCBLCCOLRCPALSVG sbixacnt\
avarbdatblocbslncvarfdscfeatfmtxfvargvarhstyjustlcarmortmorxopbdproptrakZapfSilfGlatGlocFeat\
Sill";

fn newer(file: &[u8]) -> Result<Tables, Broken> {
    let mut head = Stream::new(file);
    head.take(4)?;
    if head.u32()? == u32::from_be_bytes(*b"ttcf") {
        return Err(Broken);
    }
    head.at = 12;
    let count = head.u16()?;
    head.at = 20;
    let packed = head.u32()? as usize;
    head.at = 48;
    let mut parts = Vec::new();
    let mut whole = 0usize;
    for _ in 0..count {
        let flags = head.u8()?;
        let tag: [u8; 4] = match usize::from(flags & 63) {
            63 => head.take(4)?.try_into().map_err(|_| Broken)?,
            n => KNOWN[4 * n..4 * n + 4].try_into().map_err(|_| Broken)?,
        };
        let size = wide(&mut head)?;
        let outlines = matches!(&tag, b"glyf" | b"loca");
        // Outlines are changed by 0, and left as they are by 3; the others by 0.
        let changed = if outlines {
            flags >> 6 != 3
        } else {
            flags >> 6 != 0
        };
        let size = if changed { wide(&mut head)? } else { size };
        parts.push((tag, whole, size, changed));
        whole = whole
            .checked_add(size)
            .filter(|&w| w <= MOST)
            .ok_or(Broken)?;
    }
    let all = brotli::unpack(head.take(packed)?, whole)?;
    let data = Data(&all);
    let mut out = Tables::default();
    for (tag, at, size, changed) in parts {
        let table = data.part(at, size)?;
        match (&tag, changed) {
            (b"glyf", true) => out.shapes = Some(shapes(table)?),
            (b"loca", true) => {}
            (b"hmtx", true) => {
                out.short_widths = true;
                out.all.push((tag, table.get(1..).ok_or(Broken)?.to_vec()));
            }
            (_, true) => return Err(Broken),
            _ if USED.contains(&&tag) => out.all.push((tag, table.to_vec())),
            _ => {}
        }
    }
    Ok(out)
}

/// A number in groups of seven bits, the largest first.
fn wide(from: &mut Stream<'_>) -> Result<usize, Broken> {
    let mut out = 0usize;
    for _ in 0..5 {
        let byte = from.u8()?;
        out = out << 7 | usize::from(byte & 127);
        if byte < 128 {
            return Ok(out);
        }
    }
    Err(Broken)
}

/// A number that is most often less than 253.
fn short(from: &mut Stream<'_>) -> Result<usize, Broken> {
    Ok(match from.u8()? {
        253 => usize::from(from.u16()?),
        254 => 506 + usize::from(from.u8()?),
        255 => 253 + usize::from(from.u8()?),
        n => usize::from(n),
    })
}

/// The outlines, which WOFF2 keeps with each kind of number by itself.
fn shapes(table: &[u8]) -> Result<Vec<Shape>, Broken> {
    let mut head = Stream::new(table);
    head.u32()?;
    let count = head.u16()?;
    head.u16()?;
    let mut sizes = [0usize; 7];
    for size in &mut sizes {
        *size = head.u32()? as usize;
    }
    let mut at = 36;
    let mut stream = |size: usize| {
        let part = Data(table).part(at, size);
        at += size;
        part.map(Stream::new)
    };
    let mut contours = stream(sizes[0])?;
    let mut counts = stream(sizes[1])?;
    let mut flags = stream(sizes[2])?;
    let mut places = stream(sizes[3])?;
    let mut composed = stream(sizes[4])?;
    let mut out = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        match contours.i16()? {
            0 => out.push(Shape::Empty),
            -1 => {
                let (parts, taught) = parts(&mut composed)?;
                if taught {
                    short(&mut places)?;
                }
                out.push(Shape::Parts(parts));
            }
            n if n > 0 => {
                let mut ends = Vec::with_capacity(n as usize);
                let mut points = 0;
                for _ in 0..n {
                    points += short(&mut counts)?;
                    ends.push(points);
                }
                if points > crate::font::MOST_POINTS {
                    return Err(Broken);
                }
                let mut all = Vec::with_capacity(points);
                let (mut x, mut y) = (0i32, 0i32);
                for _ in 0..points {
                    let flag = flags.u8()?;
                    let (dx, dy) = step(flag & 127, &mut places)?;
                    x += dx;
                    y += dy;
                    all.push(Point {
                        x,
                        y,
                        on: flag < 128,
                    });
                }
                // How many instructions there are; they are not followed.
                short(&mut places)?;
                out.push(Shape::Points { points: all, ends });
            }
            _ => return Err(Broken),
        }
    }
    Ok(out)
}

/// From one point to the next: how much is in `flag`, and the rest in one to four bytes.
fn step(flag: u8, from: &mut Stream<'_>) -> Result<(i32, i32), Broken> {
    let flag = i32::from(flag);
    let mut byte = || from.u8().map(i32::from);
    let sign = |bit: i32, v: i32| if flag & bit != 0 { v } else { -v };
    Ok(match flag {
        0..=9 => (0, sign(1, ((flag & 14) << 7) + byte()?)),
        10..=19 => (sign(1, (((flag - 10) & 14) << 7) + byte()?), 0),
        20..=83 => {
            let (own, b) = (flag - 20, byte()?);
            (
                sign(1, 1 + (own & 0x30) + (b >> 4)),
                sign(2, 1 + ((own & 0x0c) << 2) + (b & 15)),
            )
        }
        84..=119 => {
            let own = flag - 84;
            let (a, b) = (byte()?, byte()?);
            (
                sign(1, 1 + ((own / 12) << 8) + a),
                sign(2, 1 + (((own % 12) >> 2) << 8) + b),
            )
        }
        120..=123 => {
            let (a, b, c) = (byte()?, byte()?, byte()?);
            (sign(1, (a << 4) + (b >> 4)), sign(2, ((b & 15) << 8) + c))
        }
        _ => {
            let (a, b, c, d) = (byte()?, byte()?, byte()?, byte()?);
            (sign(1, (a << 8) + b), sign(2, (c << 8) + d))
        }
    })
}

/// The outlines an outline is put together of, and whether instructions follow.
pub fn parts(from: &mut Stream<'_>) -> Result<(Vec<Part>, bool), Broken> {
    let mut out = Vec::new();
    let mut taught = false;
    loop {
        let (flags, glyph) = (from.u16()?, from.u16()?);
        let (x, y) = match (flags & 1 != 0, flags & 2 != 0) {
            (true, true) => (i32::from(from.i16()?), i32::from(from.i16()?)),
            (false, true) => (i32::from(from.u8()? as i8), i32::from(from.u8()? as i8)),
            // Hung on a point of what is there: it is put where that is anyway, nearly.
            (wide, false) => {
                from.take(if wide { 4 } else { 2 })?;
                (0, 0)
            }
        };
        let mut part = || from.i16().map(|v| f32::from(v) / 16384.0);
        let turn = if flags & 8 != 0 {
            let s = part()?;
            [s, 0.0, 0.0, s]
        } else if flags & 0x40 != 0 {
            [part()?, 0.0, 0.0, part()?]
        } else if flags & 0x80 != 0 {
            [part()?, part()?, part()?, part()?]
        } else {
            [1.0, 0.0, 0.0, 1.0]
        };
        out.push(Part { glyph, x, y, turn });
        taught |= flags & 0x100 != 0;
        if flags & 0x20 == 0 {
            return Ok((out, taught));
        }
        if out.len() >= 64 {
            return Err(Broken);
        }
    }
}
