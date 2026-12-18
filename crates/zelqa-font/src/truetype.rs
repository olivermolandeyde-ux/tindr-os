// SPDX-License-Identifier: Apache-2.0
//! A `no_std` TrueType reader and rasteriser (`glyf`, `loca`, `cmap`, `hmtx`).
//!
//! [`TrueTypeFont`] parses an sfnt font in memory, maps characters with a cmap
//! format 4 or 12 subtable, reads simple and composite glyph outlines and fills
//! them with an integer scanline rasteriser: 8 vertical sub-samples per pixel
//! and exact horizontal span coverage. All arithmetic is integer, so the host,
//! x86-64 and AArch64 produce the same pixels.
//!
//! [`FontCache`] keeps rasterised glyph bitmaps until a byte budget is reached
//! and then drops the least recently used glyph. [`TrueTypeFace`] wraps a cache
//! behind [`crate::Typeface`], so a TrueType font can be the primary face of a
//! [`crate::FontStack`].

use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::{FP, Style, Typeface};

/// Most points one glyph may have after composite expansion.
pub const MAX_POINTS: usize = 4096;
/// Most contours one glyph may have.
pub const MAX_CONTOURS: usize = 256;
/// Most flattened polygon vertices for one glyph rasterisation.
pub const MAX_FLAT_POINTS: usize = 32_768;
/// Largest bitmap side in pixels.
pub const MAX_BITMAP_SIDE: u32 = 2048;
/// Largest em size in pixels.
pub const MAX_SIZE: u32 = 4096;
const MAX_COMPONENTS: usize = 32;
const MAX_COMPOSITE_DEPTH: u8 = 4;
const FLATTEN_TOL_FP: i64 = 16; // 1/16 px in 1/256 px units
const MAX_SUBDIV: u8 = 8;
const AA_ROWS: i64 = 8;

/// Why a font or a glyph could not be read or rasterised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontError {
    /// A read went past the end of the font or table data.
    Truncated,
    /// The sfnt version is not TrueType (`0x00010000` or `true`).
    UnsupportedSfnt,
    /// A required table (`head`, `hhea`, `maxp`, `hmtx`, `cmap`, `loca`, `glyf`) is missing.
    MissingTable,
    /// The `head` table has the wrong magic or invalid fields.
    BadHead,
    /// The `hhea`, `maxp` or `hmtx` table has invalid counts or is too short.
    BadMetrics,
    /// The cmap table has no usable format 4 or format 12 subtable, or is corrupt.
    BadCmap,
    /// The loca table is short, not monotonic or points outside `glyf`.
    BadLoca,
    /// A glyph record is malformed or has an invalid contour count.
    BadGlyf,
    /// A composite glyph uses point-matching arguments instead of offsets.
    UnsupportedComposite,
    /// Composite nesting is too deep.
    CompositeDepth,
    /// A glyph has too many points, contours, components or curve segments.
    TooComplex,
    /// The bitmap at the requested size is too large.
    TooLarge,
    /// The glyph id is outside the font.
    BadGlyph,
    /// The requested em size is zero or larger than [`MAX_SIZE`].
    BadSize,
}

impl core::fmt::Display for FontError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let s = match self {
            FontError::Truncated => "truncated font data",
            FontError::UnsupportedSfnt => "not a TrueType font",
            FontError::MissingTable => "missing required table",
            FontError::BadHead => "invalid head table",
            FontError::BadMetrics => "invalid metrics tables",
            FontError::BadCmap => "invalid or unsupported cmap",
            FontError::BadLoca => "invalid loca table",
            FontError::BadGlyf => "malformed glyph",
            FontError::UnsupportedComposite => "unsupported composite arguments",
            FontError::CompositeDepth => "composite glyph nested too deeply",
            FontError::TooComplex => "glyph too complex",
            FontError::TooLarge => "glyph bitmap too large",
            FontError::BadGlyph => "glyph id out of range",
            FontError::BadSize => "em size out of range",
        };
        f.write_str(s)
    }
}

fn slice_at(data: &[u8], off: usize, len: usize) -> Result<&[u8], FontError> {
    off.checked_add(len)
        .and_then(|end| data.get(off..end))
        .ok_or(FontError::Truncated)
}

fn be_u16(data: &[u8], off: usize) -> Result<u16, FontError> {
    let b = slice_at(data, off, 2)?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}

fn be_i16(data: &[u8], off: usize) -> Result<i16, FontError> {
    Ok(be_u16(data, off)? as i16)
}

fn be_u32(data: &[u8], off: usize) -> Result<u32, FontError> {
    let b = slice_at(data, off, 4)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

#[derive(Debug, Clone, Copy)]
struct Table {
    off: usize,
    len: usize,
}

/// A rasterised glyph: coverage bytes in a `width × height` box.
///
/// (`left`, `top`) is the box's pixel offset from the pen origin on the
/// baseline; `top` is negative for pixels above the baseline. Rows are stored
/// top to bottom, columns left to right, one coverage byte (0..=255) per pixel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlyphBitmap {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

impl GlyphBitmap {
    /// Coverage at bitmap column `x`, row `y`; zero outside the box.
    pub fn coverage(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return 0;
        }
        self.alpha[y as usize * self.width as usize + x as usize]
    }

    /// Sum of all coverage values (total ink).
    pub fn ink(&self) -> u64 {
        self.alpha.iter().map(|&a| u64::from(a)).sum()
    }

    fn empty() -> Self {
        GlyphBitmap {
            left: 0,
            top: 0,
            width: 0,
            height: 0,
            alpha: Vec::new(),
        }
    }
}

/// A parsed TrueType font borrowed from its bytes.
#[derive(Debug, Clone)]
pub struct TrueTypeFont<'a> {
    data: &'a [u8],
    hhea: Table,
    hmtx: Table,
    cmap: Table,
    loca: Table,
    glyf: Table,
    units_per_em: u16,
    num_glyphs: u16,
    num_h_metrics: u16,
    loca_long: bool,
    cmap4: Option<usize>,
    cmap12: Option<usize>,
}

impl<'a> TrueTypeFont<'a> {
    /// Reads the sfnt directory and validates the tables needed to measure and
    /// rasterise glyphs. The font bytes stay borrowed for the font's lifetime.
    pub fn parse(data: &'a [u8]) -> Result<Self, FontError> {
        if data.len() < 12 {
            return Err(FontError::Truncated);
        }
        let sfnt = be_u32(data, 0)?;
        if sfnt != 0x0001_0000 && sfnt != 0x7472_7565 {
            return Err(FontError::UnsupportedSfnt);
        }
        let n = be_u16(data, 4)? as usize;
        if n == 0
            || 12usize
                .checked_add(n.checked_mul(16).ok_or(FontError::Truncated)?)
                .ok_or(FontError::Truncated)?
                > data.len()
        {
            return Err(FontError::Truncated);
        }
        let find = |tag: &[u8; 4]| -> Result<Option<Table>, FontError> {
            for i in 0..n {
                let rec = 12 + i * 16;
                if slice_at(data, rec, 4)? == tag {
                    let off = be_u32(data, rec + 8)? as usize;
                    let len = be_u32(data, rec + 12)? as usize;
                    slice_at(data, off, len)?;
                    return Ok(Some(Table { off, len }));
                }
            }
            Ok(None)
        };
        let req = |tag: &[u8; 4]| find(tag)?.ok_or(FontError::MissingTable);
        let head = req(b"head")?;
        let hhea = req(b"hhea")?;
        let maxp = req(b"maxp")?;
        let hmtx = req(b"hmtx")?;
        let cmap = req(b"cmap")?;
        let loca = req(b"loca")?;
        let glyf = req(b"glyf")?;

        if head.len < 54 {
            return Err(FontError::BadHead);
        }
        let hd = slice_at(data, head.off, head.len)?;
        if be_u32(hd, 12)? != 0x5F0F_3CF5 {
            return Err(FontError::BadHead);
        }
        let units_per_em = be_u16(hd, 18)?;
        if !(16..=16_384).contains(&units_per_em) {
            return Err(FontError::BadHead);
        }
        let loca_long = match be_i16(hd, 50)? {
            0 => false,
            1 => true,
            _ => return Err(FontError::BadHead),
        };

        if maxp.len < 6 {
            return Err(FontError::BadMetrics);
        }
        let num_glyphs = be_u16(slice_at(data, maxp.off, maxp.len)?, 4)?;
        if num_glyphs == 0 {
            return Err(FontError::BadMetrics);
        }
        if hhea.len < 36 {
            return Err(FontError::BadMetrics);
        }
        let num_h_metrics = be_u16(slice_at(data, hhea.off, hhea.len)?, 34)?;
        if num_h_metrics == 0 || num_h_metrics > num_glyphs {
            return Err(FontError::BadMetrics);
        }
        if hmtx.len < usize::from(num_h_metrics) * 4 {
            return Err(FontError::BadMetrics);
        }

        let entry = if loca_long { 4 } else { 2 };
        let loca_need = (usize::from(num_glyphs) + 1) * entry;
        if loca.len < loca_need {
            return Err(FontError::BadLoca);
        }
        let ld = slice_at(data, loca.off, loca.len)?;
        let mut prev = 0usize;
        for i in 0..=usize::from(num_glyphs) {
            let raw = if loca_long {
                be_u32(ld, i * 4)? as usize
            } else {
                usize::from(be_u16(ld, i * 2)?) * 2
            };
            if raw < prev || raw > glyf.len {
                return Err(FontError::BadLoca);
            }
            prev = raw;
        }

        let cd = slice_at(data, cmap.off, cmap.len)?;
        let n_sub = be_u16(cd, 2)? as usize;
        if 4usize
            .checked_add(n_sub.checked_mul(8).ok_or(FontError::Truncated)?)
            .ok_or(FontError::Truncated)?
            > cd.len()
        {
            return Err(FontError::BadCmap);
        }
        let mut cmap4 = None;
        let mut cmap12 = None;
        for i in 0..n_sub {
            let rec = 4 + i * 8;
            let plat = be_u16(cd, rec)?;
            let enc = be_u16(cd, rec + 2)?;
            let rel = be_u32(cd, rec + 4)? as usize;
            let Some(rest) = cd.get(rel..) else {
                return Err(FontError::BadCmap);
            };
            if rest.len() < 2 {
                return Err(FontError::BadCmap);
            }
            let format = be_u16(rest, 0)?;
            match format {
                4 if (plat == 3 && enc == 1) || plat == 0 => {
                    validate_cmap4(rest)?;
                    if cmap4.is_none() {
                        cmap4 = Some(cmap.off + rel);
                    }
                }
                12 if (plat == 3 && enc == 10) || (plat == 0 && enc == 4) || plat == 0 => {
                    validate_cmap12(rest)?;
                    if cmap12.is_none() {
                        cmap12 = Some(cmap.off + rel);
                    }
                }
                _ => {}
            }
        }
        if cmap4.is_none() && cmap12.is_none() {
            return Err(FontError::BadCmap);
        }

        Ok(TrueTypeFont {
            data,
            hhea,
            hmtx,
            cmap,
            loca,
            glyf,
            units_per_em,
            num_glyphs,
            num_h_metrics,
            loca_long,
            cmap4,
            cmap12,
        })
    }

    /// Font units per em (16..=16384).
    pub fn units_per_em(&self) -> u16 {
        self.units_per_em
    }

    /// Number of glyphs in the font.
    pub fn glyph_count(&self) -> u16 {
        self.num_glyphs
    }

    /// Ascender in font units (positive, above the baseline).
    pub fn ascender(&self) -> i16 {
        be_i16(self.data, self.hhea.off + 4).unwrap_or(0)
    }

    /// Descender in font units (negative, below the baseline).
    pub fn descender(&self) -> i16 {
        be_i16(self.data, self.hhea.off + 6).unwrap_or(0)
    }

    /// Glyph id for `c`, or `None` if the font does not map it.
    pub fn glyph_id(&self, c: char) -> Option<u16> {
        self.try_glyph_id(c).ok().flatten()
    }

    fn try_glyph_id(&self, c: char) -> Result<Option<u16>, FontError> {
        let cp = c as u32;
        if let Some(base) = self.cmap12
            && let Some(gid) = self.lookup_cmap12(base, cp)?
        {
            return Ok(Some(gid));
        }
        if cp <= 0xFFFF
            && let Some(base) = self.cmap4
            && let Some(gid) = self.lookup_cmap4(base, cp as u16)?
        {
            return Ok(Some(gid));
        }
        Ok(None)
    }

    /// Horizontal advance of `gid` in font units.
    pub fn advance_units(&self, gid: u16) -> Result<u16, FontError> {
        if gid >= self.num_glyphs {
            return Err(FontError::BadGlyph);
        }
        let idx = gid.min(self.num_h_metrics - 1);
        be_u16(self.data, self.hmtx.off + usize::from(idx) * 4)
    }

    fn lookup_cmap12(&self, base: usize, cp: u32) -> Result<Option<u16>, FontError> {
        let groups = be_u32(self.data, base + 12)? as usize;
        let mut lo = 0usize;
        let mut hi = groups;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let at = base + 16 + mid * 12;
            let end = be_u32(self.data, at + 4)?;
            if end < cp {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo >= groups {
            return Ok(None);
        }
        let at = base + 16 + lo * 12;
        let start = be_u32(self.data, at)?;
        let end = be_u32(self.data, at + 4)?;
        if cp < start || cp > end {
            return Ok(None);
        }
        let start_gid = u64::from(be_u32(self.data, at + 8)?);
        let gid = start_gid + u64::from(cp - start);
        Ok((gid != 0 && gid < u64::from(self.num_glyphs)).then_some(gid as u16))
    }

    fn lookup_cmap4(&self, base: usize, cp: u16) -> Result<Option<u16>, FontError> {
        let seg2 = usize::from(be_u16(self.data, base + 6)?);
        let seg = seg2 / 2;
        let ends = base + 14;
        let mut lo = 0usize;
        let mut hi = seg;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if be_u16(self.data, ends + mid * 2)? < cp {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo >= seg {
            return Ok(None);
        }
        let starts = ends + seg2 + 2;
        let deltas = starts + seg2;
        let ranges = deltas + seg2;
        let start = be_u16(self.data, starts + lo * 2)?;
        if cp < start {
            return Ok(None);
        }
        let delta = be_u16(self.data, deltas + lo * 2)?;
        let range_at = ranges + lo * 2;
        let range = be_u16(self.data, range_at)?;
        let gid = if range == 0 {
            cp.wrapping_add(delta)
        } else {
            let addr = range_at + usize::from(range) + usize::from(cp - start) * 2;
            let end = self.cmap.off + self.cmap.len;
            if addr + 2 > end {
                return Err(FontError::BadCmap);
            }
            let g = be_u16(self.data, addr)?;
            if g == 0 { 0 } else { g.wrapping_add(delta) }
        };
        Ok((gid != 0 && gid < self.num_glyphs).then_some(gid))
    }

    /// Rasterises `gid` at an em size of `size` pixels, with the pen origin at
    /// the baseline. The bitmap is relative to that origin and is not cached.
    pub fn glyph_bitmap(&self, gid: u16, size: u32) -> Result<GlyphBitmap, FontError> {
        if size == 0 || size > MAX_SIZE {
            return Err(FontError::BadSize);
        }
        if gid >= self.num_glyphs {
            return Err(FontError::BadGlyph);
        }
        let mut outline = Outline::default();
        self.read_glyph(gid, 0, &mut outline)?;
        if outline.points.is_empty() {
            return Ok(GlyphBitmap::empty());
        }
        let size_i = i64::from(size);
        let units = i64::from(self.units_per_em);
        let fp = i64::from(FP);
        let mut polys: Vec<(i32, i32)> = Vec::new();
        let mut ends: Vec<usize> = Vec::new();
        let mut first = 0usize;
        for &end in &outline.ends {
            let end = end + 1;
            let contour = &outline.points[first..end];
            first = end;
            if contour.len() < 2 {
                continue;
            }
            let mut px: Vec<PxPoint> = Vec::with_capacity(contour.len());
            for p in contour {
                let x = i64::from(p.x) * size_i * fp / units;
                let y = -(i64::from(p.y) * size_i * fp / units);
                if !(-(1 << 24)..=(1 << 24)).contains(&x) || !(-(1 << 24)..=(1 << 24)).contains(&y)
                {
                    return Err(FontError::TooLarge);
                }
                px.push(PxPoint { x, y, on: p.on });
            }
            flatten_contour(&px, &mut polys, &mut ends)?;
        }
        if polys.is_empty() {
            return Ok(GlyphBitmap::empty());
        }
        rasterize(&polys, &ends)
    }

    fn read_glyph(&self, gid: u16, depth: u8, out: &mut Outline) -> Result<(), FontError> {
        if gid >= self.num_glyphs {
            return Err(FontError::BadGlyph);
        }
        let (off0, off1) = self.loca_range(gid)?;
        if off0 == off1 {
            return Ok(());
        }
        let base = self.glyf.off + off0;
        let len = off1 - off0;
        let d = slice_at(self.data, base, len)?;
        if len < 10 {
            return Err(FontError::BadGlyf);
        }
        let nc = be_i16(d, 0)?;
        if nc > 0 {
            let nc = nc as usize;
            if nc > MAX_CONTOURS {
                return Err(FontError::TooComplex);
            }
            let mut prev_end = 0u16;
            let mut last_end = 0u16;
            for i in 0..nc {
                let e = be_u16(d, 10 + i * 2)?;
                if i > 0 && e <= prev_end {
                    return Err(FontError::BadGlyf);
                }
                prev_end = e;
                last_end = e;
            }
            let n_points = usize::from(last_end) + 1;
            if n_points > MAX_POINTS {
                return Err(FontError::TooComplex);
            }
            let instr_at = 10 + nc * 2;
            let instr_len = usize::from(be_u16(d, instr_at)?);
            let mut at = instr_at + 2 + instr_len;
            if at > len {
                return Err(FontError::BadGlyf);
            }
            let mut flags: Vec<u8> = Vec::with_capacity(n_points);
            while flags.len() < n_points {
                let f = *d.get(at).ok_or(FontError::BadGlyf)?;
                at += 1;
                flags.push(f);
                if f & 0x08 != 0 {
                    let repeat = usize::from(*d.get(at).ok_or(FontError::BadGlyf)?);
                    at += 1;
                    if flags.len() + repeat > n_points {
                        return Err(FontError::BadGlyf);
                    }
                    for _ in 0..repeat {
                        flags.push(f);
                    }
                }
            }
            let mut xs: Vec<i32> = Vec::with_capacity(n_points);
            let mut x = 0i32;
            for &f in &flags {
                if f & 0x02 != 0 {
                    let v = i32::from(*d.get(at).ok_or(FontError::BadGlyf)?);
                    at += 1;
                    x += if f & 0x10 != 0 { v } else { -v };
                } else if f & 0x10 == 0 {
                    x += i32::from(be_i16(d, at)?);
                    at += 2;
                }
                xs.push(x);
            }
            let mut ys: Vec<i32> = Vec::with_capacity(n_points);
            let mut y = 0i32;
            for &f in &flags {
                if f & 0x04 != 0 {
                    let v = i32::from(*d.get(at).ok_or(FontError::BadGlyf)?);
                    at += 1;
                    y += if f & 0x20 != 0 { v } else { -v };
                } else if f & 0x20 == 0 {
                    y += i32::from(be_i16(d, at)?);
                    at += 2;
                }
                ys.push(y);
            }
            if out.points.len() + n_points > MAX_POINTS || out.ends.len() + nc > MAX_CONTOURS {
                return Err(FontError::TooComplex);
            }
            let base_index = out.points.len();
            for i in 0..n_points {
                out.points.push(RawPoint {
                    x: xs[i],
                    y: ys[i],
                    on: flags[i] & 1 != 0,
                });
            }
            for i in 0..nc {
                let end = be_u16(d, 10 + i * 2)?;
                out.ends.push(base_index + usize::from(end));
            }
            Ok(())
        } else if nc == -1 {
            if depth >= MAX_COMPOSITE_DEPTH {
                return Err(FontError::CompositeDepth);
            }
            let mut at = 10usize;
            let mut components = 0usize;
            loop {
                components += 1;
                if components > MAX_COMPONENTS {
                    return Err(FontError::TooComplex);
                }
                let flags = be_u16(d, at)?;
                let comp_gid = be_u16(d, at + 2)?;
                at += 4;
                if flags & 0x0002 == 0 {
                    return Err(FontError::UnsupportedComposite);
                }
                let (dx, dy) = if flags & 0x0001 != 0 {
                    let a = be_i16(d, at)?;
                    let b = be_i16(d, at + 2)?;
                    at += 4;
                    (i32::from(a), i32::from(b))
                } else {
                    let a = *d.get(at).ok_or(FontError::BadGlyf)? as i8;
                    let b = *d.get(at + 1).ok_or(FontError::BadGlyf)? as i8;
                    at += 2;
                    (i32::from(a), i32::from(b))
                };
                let one = 1 << 14;
                let (xx, xy, yx, yy) = if flags & 0x0008 != 0 {
                    let s = i32::from(be_i16(d, at)?);
                    at += 2;
                    (s, 0, 0, s)
                } else if flags & 0x0040 != 0 {
                    let sx = i32::from(be_i16(d, at)?);
                    let sy = i32::from(be_i16(d, at + 2)?);
                    at += 4;
                    (sx, 0, 0, sy)
                } else if flags & 0x0080 != 0 {
                    let a = i32::from(be_i16(d, at)?);
                    let b = i32::from(be_i16(d, at + 2)?);
                    let c = i32::from(be_i16(d, at + 4)?);
                    let e = i32::from(be_i16(d, at + 6)?);
                    at += 8;
                    (a, b, c, e)
                } else {
                    (one, 0, 0, one)
                };
                let mut child = Outline::default();
                self.read_glyph(comp_gid, depth + 1, &mut child)?;
                if out.points.len() + child.points.len() > MAX_POINTS
                    || out.ends.len() + child.ends.len() > MAX_CONTOURS
                {
                    return Err(FontError::TooComplex);
                }
                let base_index = out.points.len();
                for p in &child.points {
                    let nx =
                        ((i64::from(p.x) * i64::from(xx) + i64::from(p.y) * i64::from(yx) + 8192)
                            >> 14)
                            + i64::from(dx);
                    let ny =
                        ((i64::from(p.x) * i64::from(xy) + i64::from(p.y) * i64::from(yy) + 8192)
                            >> 14)
                            + i64::from(dy);
                    if !(i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&nx)
                        || !(i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&ny)
                    {
                        return Err(FontError::BadGlyf);
                    }
                    out.points.push(RawPoint {
                        x: nx as i32,
                        y: ny as i32,
                        on: p.on,
                    });
                }
                for &e in &child.ends {
                    out.ends.push(base_index + e);
                }
                if flags & 0x0020 == 0 {
                    break;
                }
            }
            Ok(())
        } else {
            Err(FontError::BadGlyf)
        }
    }

    fn loca_range(&self, gid: u16) -> Result<(usize, usize), FontError> {
        let i = usize::from(gid);
        let ld = slice_at(self.data, self.loca.off, self.loca.len)?;
        let read = |k: usize| -> Result<usize, FontError> {
            if self.loca_long {
                Ok(be_u32(ld, k * 4)? as usize)
            } else {
                Ok(usize::from(be_u16(ld, k * 2)?) * 2)
            }
        };
        let a = read(i)?;
        let b = read(i + 1)?;
        if a > b || b > self.glyf.len {
            return Err(FontError::BadLoca);
        }
        Ok((a, b))
    }
}

fn validate_cmap4(rest: &[u8]) -> Result<(), FontError> {
    let length = usize::from(be_u16(rest, 2)?);
    if length < 16 || length > rest.len() {
        return Err(FontError::BadCmap);
    }
    let seg2 = usize::from(be_u16(rest, 6)?);
    if seg2 < 2 || seg2 % 2 != 0 || seg2 / 2 > 1280 {
        return Err(FontError::BadCmap);
    }
    let seg = seg2 / 2;
    if 16 + seg * 8 > length {
        return Err(FontError::BadCmap);
    }
    let ends = 14;
    let mut prev = 0u16;
    for i in 0..seg {
        let e = be_u16(rest, ends + i * 2)?;
        if i > 0 && e <= prev {
            return Err(FontError::BadCmap);
        }
        let start = be_u16(rest, ends + seg2 + 2 + i * 2)?;
        if start > e {
            return Err(FontError::BadCmap);
        }
        prev = e;
    }
    if prev != 0xFFFF {
        return Err(FontError::BadCmap);
    }
    Ok(())
}

fn validate_cmap12(rest: &[u8]) -> Result<(), FontError> {
    if rest.len() < 16 {
        return Err(FontError::BadCmap);
    }
    let length = be_u32(rest, 4)? as usize;
    let groups = be_u32(rest, 12)? as usize;
    let need = 16usize
        .checked_add(groups.checked_mul(12).ok_or(FontError::BadCmap)?)
        .ok_or(FontError::BadCmap)?;
    if length < need || length > rest.len() {
        return Err(FontError::BadCmap);
    }
    let mut prev_end: Option<u32> = None;
    for i in 0..groups {
        let at = 16 + i * 12;
        let start = be_u32(rest, at)?;
        let end = be_u32(rest, at + 4)?;
        if start > end || prev_end.is_some_and(|p| start <= p) {
            return Err(FontError::BadCmap);
        }
        prev_end = Some(end);
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct RawPoint {
    x: i32,
    y: i32,
    on: bool,
}

#[derive(Default)]
struct Outline {
    points: Vec<RawPoint>,
    ends: Vec<usize>,
}

#[derive(Clone, Copy)]
struct PxPoint {
    x: i64,
    y: i64,
    on: bool,
}

fn push_flat(out: &mut Vec<(i32, i32)>, p: (i64, i64)) -> Result<(), FontError> {
    if out.len() >= MAX_FLAT_POINTS {
        return Err(FontError::TooComplex);
    }
    if out.last() != Some(&(p.0 as i32, p.1 as i32)) {
        out.push((p.0 as i32, p.1 as i32));
    }
    Ok(())
}

fn mid(a: (i64, i64), b: (i64, i64)) -> (i64, i64) {
    ((a.0 + b.0) >> 1, (a.1 + b.1) >> 1)
}

fn flatten_quad(
    out: &mut Vec<(i32, i32)>,
    p0: (i64, i64),
    c: (i64, i64),
    p1: (i64, i64),
    depth: u8,
) -> Result<(), FontError> {
    let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
    let (cx, cy) = (c.0 - p0.0, c.1 - p0.1);
    let cross = (dx * cy - dy * cx).abs();
    let len = crate::isqrt(dx * dx + dy * dy);
    if len == 0 || cross <= FLATTEN_TOL_FP * len || depth >= MAX_SUBDIV {
        return push_flat(out, p1);
    }
    let m01 = mid(p0, c);
    let m12 = mid(c, p1);
    let m = mid(m01, m12);
    flatten_quad(out, p0, m01, m, depth + 1)?;
    flatten_quad(out, m, m12, p1, depth + 1)
}

fn flatten_contour(
    pts: &[PxPoint],
    polys: &mut Vec<(i32, i32)>,
    ends: &mut Vec<usize>,
) -> Result<(), FontError> {
    let n = pts.len();
    let mut seq: Vec<PxPoint> = Vec::with_capacity(n + 1);
    if pts[0].on {
        seq.extend_from_slice(pts);
    } else if pts[n - 1].on {
        seq.push(pts[n - 1]);
        seq.extend_from_slice(&pts[..n - 1]);
    } else {
        // No on-curve point: TrueType inserts one halfway between the last and first point.
        let m = mid((pts[n - 1].x, pts[n - 1].y), (pts[0].x, pts[0].y));
        seq.push(PxPoint {
            x: m.0,
            y: m.1,
            on: true,
        });
        seq.extend_from_slice(pts);
    }
    let start = polys.len();
    push_flat(polys, (seq[0].x, seq[0].y))?;
    let mut cur = (seq[0].x, seq[0].y);
    let mut i = 1usize;
    while i < seq.len() {
        let p = seq[i];
        if p.on {
            push_flat(polys, (p.x, p.y))?;
            cur = (p.x, p.y);
            i += 1;
        } else {
            let next = if i + 1 < seq.len() {
                seq[i + 1]
            } else {
                seq[0]
            };
            if next.on {
                flatten_quad(polys, cur, (p.x, p.y), (next.x, next.y), 0)?;
                cur = (next.x, next.y);
                if i + 1 < seq.len() {
                    i += 2;
                } else {
                    i += 1;
                }
            } else {
                let m = mid((p.x, p.y), (next.x, next.y));
                flatten_quad(polys, cur, (p.x, p.y), m, 0)?;
                cur = m;
                i += 1;
            }
        }
    }
    if polys.len() - start < 3 {
        polys.truncate(start);
        return Ok(());
    }
    // Drop a closing vertex that repeats the first vertex of the contour.
    let first = polys[start];
    while polys.len() - start > 3 && polys.last() == Some(&first) {
        polys.pop();
    }
    ends.push(polys.len());
    Ok(())
}

fn add_span(row: &mut [u32], xa: i64, xb: i64, px0: i64, fp: i64) {
    if xb <= xa || row.is_empty() {
        return;
    }
    let last_col = px0 + row.len() as i64 - 1;
    let c0 = xa.div_euclid(fp).clamp(px0, last_col);
    let c1 = (xb - 1).div_euclid(fp).clamp(px0, last_col);
    for col in c0..=c1 {
        let left = xa.max(col * fp);
        let right = xb.min((col + 1) * fp);
        if right > left {
            row[(col - px0) as usize] += (right - left) as u32;
        }
    }
}

fn rasterize(points: &[(i32, i32)], ends: &[usize]) -> Result<GlyphBitmap, FontError> {
    let fp = i64::from(FP);
    let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for &(x, y) in points {
        x0 = x0.min(i64::from(x));
        y0 = y0.min(i64::from(y));
        x1 = x1.max(i64::from(x));
        y1 = y1.max(i64::from(y));
    }
    if x0 >= x1 || y0 >= y1 {
        return Ok(GlyphBitmap::empty());
    }
    let px0 = x0.div_euclid(fp);
    let px1 = (x1 - 1).div_euclid(fp);
    let py0 = y0.div_euclid(fp);
    let py1 = (y1 - 1).div_euclid(fp);
    let width = px1 - px0 + 1;
    let height = py1 - py0 + 1;
    if width <= 0 || height <= 0 {
        return Ok(GlyphBitmap::empty());
    }
    if width > i64::from(MAX_BITMAP_SIDE) || height > i64::from(MAX_BITMAP_SIDE) {
        return Err(FontError::TooLarge);
    }
    let width = width as usize;
    let height = height as usize;
    let mut alpha = vec![0u8; width * height];
    let mut row = vec![0u32; width];
    let mut crossings: Vec<(i64, i32)> = Vec::new();
    let mut contours: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    for &end in ends {
        if end > points.len() || end < start {
            return Err(FontError::BadGlyf);
        }
        if end - start >= 3 {
            contours.push((start, end));
        }
        start = end;
    }
    for (row_idx, row_cov) in alpha.chunks_exact_mut(width).enumerate() {
        row.fill(0);
        let py = py0 + row_idx as i64;
        for sub in 0..AA_ROWS {
            let sy = py * fp + (2 * sub + 1) * fp / (2 * AA_ROWS);
            crossings.clear();
            for &(cs, ce) in &contours {
                let n = ce - cs;
                for i in 0..n {
                    let (ax, ay) = (i64::from(points[cs + i].0), i64::from(points[cs + i].1));
                    let next = if i + 1 < n { cs + i + 1 } else { cs };
                    let (bx, by) = (i64::from(points[next].0), i64::from(points[next].1));
                    if ay == by {
                        continue;
                    }
                    let dir = if ay <= sy && sy < by {
                        1
                    } else if by <= sy && sy < ay {
                        -1
                    } else {
                        continue;
                    };
                    let x = ax + (sy - ay) * (bx - ax) / (by - ay);
                    crossings.push((x, dir));
                }
            }
            if crossings.is_empty() {
                continue;
            }
            crossings.sort_by_key(|c| c.0);
            let mut wind = 0i32;
            let mut prev = crossings[0].0;
            for &(x, dir) in &crossings {
                if wind != 0 && x > prev {
                    add_span(&mut row, prev, x, px0, fp);
                }
                wind += dir;
                prev = x;
            }
        }
        for (col, &cov) in row.iter().enumerate() {
            if cov > 0 {
                // One full pixel over 8 sub-rows gives 8 * 256 = 2048.
                let a = ((u64::from(cov) * 255 + 1024) / 2048).min(255) as u8;
                if a > 0 {
                    row_cov[col] = a;
                }
            }
        }
    }
    Ok(GlyphBitmap {
        left: px0 as i32,
        top: py0 as i32,
        width: width as u32,
        height: height as u32,
        alpha,
    })
}

#[derive(Debug)]
struct CacheEntry {
    gid: u16,
    size: u32,
    last_use: u64,
    bitmap: GlyphBitmap,
}

/// Cache counters reported by [`FontCache::stats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    pub hits: u32,
    pub misses: u32,
    pub evictions: u32,
    pub entries: usize,
    pub bytes: usize,
}

/// A least-recently-used cache of rasterised glyph bitmaps for one font.
///
/// The cache holds at most `budget` bytes of coverage data. A single glyph
/// larger than the budget is still cached, alone; the next glyph clears it.
#[derive(Debug)]
pub struct FontCache<'a> {
    font: TrueTypeFont<'a>,
    entries: Vec<CacheEntry>,
    budget: usize,
    bytes: usize,
    clock: u64,
    hits: u32,
    misses: u32,
    evictions: u32,
}

impl<'a> FontCache<'a> {
    /// Wraps `font` with a cache budget in bytes (coverage bytes, not headers).
    pub fn new(font: TrueTypeFont<'a>, budget: usize) -> Self {
        FontCache {
            font,
            entries: Vec::new(),
            budget,
            bytes: 0,
            clock: 0,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    /// The cached font.
    pub fn font(&self) -> &TrueTypeFont<'a> {
        &self.font
    }

    /// Cache hit, miss and eviction counters.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
            entries: self.entries.len(),
            bytes: self.bytes,
        }
    }

    /// Bitmap for `gid` at `size` px, rasterised on the first use and cached.
    pub fn bitmap(&mut self, gid: u16, size: u32) -> Result<&GlyphBitmap, FontError> {
        self.clock = self.clock.wrapping_add(1);
        let now = self.clock;
        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.gid == gid && e.size == size)
        {
            self.hits = self.hits.saturating_add(1);
            self.entries[pos].last_use = now;
            return Ok(&self.entries[pos].bitmap);
        }
        self.misses = self.misses.saturating_add(1);
        let bitmap = self.font.glyph_bitmap(gid, size)?;
        let bytes = bitmap.alpha.len();
        if bytes > self.budget {
            self.evictions = self.evictions.saturating_add(self.entries.len() as u32);
            self.entries.clear();
            self.bytes = 0;
        } else {
            while self.bytes + bytes > self.budget && !self.entries.is_empty() {
                let oldest = self
                    .entries
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, e)| e.last_use)
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                self.bytes -= self.entries[oldest].bitmap.alpha.len();
                self.entries.remove(oldest);
                self.evictions = self.evictions.saturating_add(1);
            }
        }
        self.bytes += bytes;
        self.entries.push(CacheEntry {
            gid,
            size,
            last_use: now,
            bitmap,
        });
        Ok(&self.entries[self.entries.len() - 1].bitmap)
    }

    /// Bitmap for `c` at `size` px; `Ok(None)` if the font has no glyph for it.
    pub fn bitmap_for_char(
        &mut self,
        c: char,
        size: u32,
    ) -> Result<Option<&GlyphBitmap>, FontError> {
        let Some(gid) = self.font.glyph_id(c) else {
            return Ok(None);
        };
        self.bitmap(gid, size).map(Some)
    }
}

/// A [`Typeface`] backed by a TrueType font and an internal [`FontCache`].
///
/// Missing characters measure zero and draw nothing; put a fallback face after
/// this one in a [`crate::FontStack`]. The pen position is snapped to a whole
/// pixel before drawing, so the cached bitmap is the same at any sub-pixel x.
#[derive(Debug)]
pub struct TrueTypeFace<'a> {
    cache: RefCell<FontCache<'a>>,
}

impl<'a> TrueTypeFace<'a> {
    /// Parses `data` and creates a face whose bitmap cache holds `budget` bytes.
    pub fn new(data: &'a [u8], budget: usize) -> Result<Self, FontError> {
        let font = TrueTypeFont::parse(data)?;
        Ok(TrueTypeFace {
            cache: RefCell::new(FontCache::new(font, budget)),
        })
    }

    /// Snapshot of the cache counters.
    pub fn cache_stats(&self) -> CacheStats {
        self.cache.borrow().stats()
    }

    /// Font units per em of the wrapped font.
    pub fn units_per_em(&self) -> u16 {
        self.cache.borrow().font().units_per_em()
    }
}

impl Typeface for TrueTypeFace<'_> {
    fn has_glyph(&self, c: char) -> bool {
        self.cache.borrow().font().glyph_id(c).is_some()
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        let cache = self.cache.borrow();
        let font = cache.font();
        let units = font
            .glyph_id(c)
            .and_then(|g| font.advance_units(g).ok())
            .unwrap_or(0);
        let base = (i64::from(units) * i64::from(style.size) * i64::from(FP)
            / i64::from(font.units_per_em().max(1))) as i32;
        base + (i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000) as i32
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let mut cache = self.cache.borrow_mut();
        let Ok(Some(bitmap)) = cache.bitmap_for_char(c, style.size) else {
            return;
        };
        let ox = x.div_euclid(FP);
        let oy = baseline.div_euclid(FP);
        let (w, h) = (bitmap.width as i32, bitmap.height as i32);
        for row in 0..h {
            for col in 0..w {
                let a = bitmap.alpha[row as usize * bitmap.width as usize + col as usize];
                if a > 0 {
                    plot(ox + bitmap.left + col, oy + bitmap.top + row, a);
                }
            }
        }
    }
}
