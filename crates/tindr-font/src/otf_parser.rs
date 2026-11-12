// SPDX-License-Identifier: Apache-2.0
//! Build-time reader for Fjord Sans: OpenType/CFF outlines and GPOS class kerning.
//! Flattened polygons are emitted as integer font-unit vertices for the runtime
//! rasteriser. This module is used by `build.rs` and by host tests; it is not
//! compiled into the kernel.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::format;
use std::string::{String, ToString};
use std::vec::Vec;

#[derive(Debug, Clone)]
pub struct Font {
    pub units: u16,
    pub glyphs: BTreeMap<char, Glyph>,
    /// Sorted (left, right, x-advance in font units). Several GPOS lookups may
    /// contribute to the same pair; values are summed.
    pub kerns: Vec<(char, char, i16)>,
}

#[derive(Debug, Clone)]
pub struct Glyph {
    pub advance: u16,
    pub contours: Vec<Vec<(i16, i16)>>,
}

#[derive(Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn err(m: impl Into<String>) -> Error {
    Error(m.into())
}

struct Reader<'a> {
    d: &'a [u8],
}

impl<'a> Reader<'a> {
    fn at(&self, off: usize, n: usize) -> Result<&'a [u8], Error> {
        self.d
            .get(off..off.checked_add(n).ok_or_else(|| err("overflow"))?)
            .ok_or_else(|| err("truncated OpenType table"))
    }
    fn u16(&self, off: usize) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.at(off, 2)?.try_into().unwrap()))
    }
    fn i16(&self, off: usize) -> Result<i16, Error> {
        Ok(i16::from_be_bytes(self.at(off, 2)?.try_into().unwrap()))
    }
    fn u32(&self, off: usize) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(self.at(off, 4)?.try_into().unwrap()))
    }
    fn u8(&self, off: usize) -> Result<u8, Error> {
        Ok(self.at(off, 1)?[0])
    }
}

fn table<'a>(r: &Reader<'a>, tag: &[u8; 4]) -> Result<&'a [u8], Error> {
    if r.d.len() < 12 {
        return Err(err("truncated sfnt header"));
    }
    let n = r.u16(4)? as usize;
    for i in 0..n {
        let o = 12 + i * 16;
        if r.at(o, 16)?[0..4] == tag[..] {
            let off = r.u32(o + 8)? as usize;
            let len = r.u32(o + 12)? as usize;
            return r.at(off, len);
        }
    }
    Err(err(format!(
        "missing {} table",
        std::str::from_utf8(tag).unwrap_or("?")
    )))
}

/// Parses Fjord Sans (or any similarly simple CFF OpenType font with GPOS pair kerning).
pub fn parse(data: &[u8]) -> Result<Font, Error> {
    let r = Reader { d: data };
    let sfnt = r.u32(0)?;
    if sfnt != 0x4F54_544F && sfnt != 0x0001_0000 {
        // OTTO or TrueType 1.0 — we only support OTTO/CFF here.
        if sfnt != 0x4F54_544F {
            return Err(err(format!("unsupported sfnt tag {sfnt:#010x}, want OTTO")));
        }
    }
    let cmap = table(&r, b"cmap")?;
    let hmtx = table(&r, b"hmtx")?;
    let hhea = table(&r, b"hhea")?;
    let head = table(&r, b"head")?;
    let cff = table(&r, b"CFF ")?;
    let gpos = table(&r, b"GPOS").ok();
    let units = Reader { d: head }.u16(18)?;
    let n_metrics = Reader { d: hhea }.u16(34)? as usize;
    let map = parse_cmap(cmap)?;
    let n_glyphs = map.values().copied().max().unwrap_or(0) as usize + 1;
    let advances = parse_hmtx(hmtx, n_metrics, n_glyphs.max(1))?;
    let outlines = parse_cff(cff)?;
    if outlines.len() < n_glyphs {
        return Err(err("CFF has fewer glyphs than cmap"));
    }
    let mut glyphs = BTreeMap::new();
    for (&ch, &gid) in &map {
        let adv = *advances
            .get(gid as usize)
            .ok_or_else(|| err("hmtx short"))?;
        let contours = flatten(&outlines[gid as usize]);
        glyphs.insert(
            ch,
            Glyph {
                advance: adv,
                contours,
            },
        );
    }
    let mut kerns = Vec::new();
    if let Some(gpos) = gpos {
        let gid_to_ch: BTreeMap<u16, char> = map.iter().map(|(&c, &g)| (g, c)).collect();
        for (a, b, v) in parse_gpos(gpos)? {
            if let (Some(&l), Some(&r)) = (gid_to_ch.get(&a), gid_to_ch.get(&b)) {
                kerns.push((l, r, v));
            }
        }
        kerns.sort_by_key(|&(l, r, _)| (l, r));
        // Sum duplicates (multiple lookups).
        let mut merged: Vec<(char, char, i16)> = Vec::new();
        for (l, r, v) in kerns {
            if let Some(last) = merged.last_mut()
                && last.0 == l
                && last.1 == r
            {
                last.2 = last.2.saturating_add(v);
                continue;
            }
            if v != 0 {
                merged.push((l, r, v));
            }
        }
        kerns = merged;
    }
    Ok(Font {
        units,
        glyphs,
        kerns,
    })
}

fn parse_cmap(data: &[u8]) -> Result<BTreeMap<char, u16>, Error> {
    let r = Reader { d: data };
    let n = r.u16(2)? as usize;
    let mut chosen = None;
    for i in 0..n {
        let o = 4 + i * 8;
        let plat = r.u16(o)?;
        let enc = r.u16(o + 2)?;
        let off = r.u32(o + 4)? as usize;
        let fmt = r.u16(off)?;
        if fmt == 4 && (plat == 3 && enc == 1 || plat == 0) {
            chosen = Some(off);
            if plat == 3 {
                break;
            }
        }
    }
    let off = chosen.ok_or_else(|| err("no cmap format 4"))?;
    parse_cmap4(&data[off..])
}

fn parse_cmap4(data: &[u8]) -> Result<BTreeMap<char, u16>, Error> {
    let r = Reader { d: data };
    let seg_x2 = r.u16(6)? as usize;
    let seg = seg_x2 / 2;
    let ends = 14;
    let starts = ends + seg_x2 + 2;
    let deltas = starts + seg_x2;
    let range_off = deltas + seg_x2;
    let mut map = BTreeMap::new();
    for i in 0..seg {
        let end = r.u16(ends + i * 2)?;
        let start = r.u16(starts + i * 2)?;
        let delta = r.i16(deltas + i * 2)?;
        let ro = r.u16(range_off + i * 2)?;
        for c in start..=end {
            let gid = if ro == 0 {
                (c as i32 + delta as i32) as u16
            } else {
                let addr = range_off + i * 2 + ro as usize + (c - start) as usize * 2;
                let g = r.u16(addr)?;
                if g == 0 {
                    0
                } else {
                    (g as i32 + delta as i32) as u16
                }
            };
            if gid != 0
                && let Some(ch) = char::from_u32(c as u32)
            {
                map.insert(ch, gid);
            }
            if c == 0xFFFF {
                break;
            }
        }
    }
    Ok(map)
}

fn parse_hmtx(data: &[u8], n_metrics: usize, n_glyphs: usize) -> Result<Vec<u16>, Error> {
    let r = Reader { d: data };
    let mut adv = Vec::with_capacity(n_glyphs);
    for i in 0..n_glyphs {
        if i < n_metrics {
            adv.push(r.u16(i * 4)?);
        } else if n_metrics == 0 {
            adv.push(0);
        } else {
            adv.push(r.u16((n_metrics - 1) * 4)?);
        }
    }
    Ok(adv)
}

// --- CFF ---

struct Index<'a> {
    data: Vec<&'a [u8]>,
}

fn parse_index(data: &[u8], off: usize) -> Result<(Index<'_>, usize), Error> {
    let r = Reader { d: data };
    let count = r.u16(off)? as usize;
    if count == 0 {
        return Ok((Index { data: Vec::new() }, off + 2));
    }
    let off_size = r.u8(off + 2)? as usize;
    if !(1..=4).contains(&off_size) {
        return Err(err("bad CFF offSize"));
    }
    let offs_at = off + 3;
    let mut offs = Vec::with_capacity(count + 1);
    for i in 0..=count {
        let mut v = 0u32;
        for j in 0..off_size {
            v = (v << 8) | r.u8(offs_at + i * off_size + j)? as u32;
        }
        offs.push(v as usize);
    }
    let data_at = offs_at + (count + 1) * off_size;
    // offsets are 1-based from data_at
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let a = offs[i]
            .checked_sub(1)
            .ok_or_else(|| err("bad CFF INDEX offset"))?;
        let b = offs[i + 1]
            .checked_sub(1)
            .ok_or_else(|| err("bad CFF INDEX offset"))?;
        items.push(r.at(data_at + a, b.saturating_sub(a))?);
    }
    let end = data_at + offs[count].saturating_sub(1);
    Ok((Index { data: items }, end))
}

fn cff_int(data: &[u8], i: &mut usize) -> Result<i32, Error> {
    let b = *data.get(*i).ok_or_else(|| err("truncated CFF number"))?;
    *i += 1;
    Ok(if (32..=246).contains(&b) {
        b as i32 - 139
    } else if (247..=250).contains(&b) {
        let b0 = *data.get(*i).ok_or_else(|| err("truncated CFF number"))?;
        *i += 1;
        (b as i32 - 247) * 256 + b0 as i32 + 108
    } else if (251..=254).contains(&b) {
        let b0 = *data.get(*i).ok_or_else(|| err("truncated CFF number"))?;
        *i += 1;
        -(b as i32 - 251) * 256 - b0 as i32 - 108
    } else if b == 28 {
        let hi = *data.get(*i).ok_or_else(|| err("truncated CFF number"))? as i16;
        let lo = *data
            .get(*i + 1)
            .ok_or_else(|| err("truncated CFF number"))? as i16;
        *i += 2;
        ((hi as u16) << 8 | lo as u16) as i16 as i32
    } else if b == 29 {
        let mut v = 0u32;
        for _ in 0..4 {
            v = (v << 8) | *data.get(*i).ok_or_else(|| err("truncated CFF number"))? as u32;
            *i += 1;
        }
        v as i32
    } else {
        return Err(err(format!("bad CFF number b0={b}")));
    })
}

struct Dict {
    values: BTreeMap<u16, Vec<i32>>,
}

fn parse_dict(data: &[u8]) -> Result<Dict, Error> {
    let mut values = BTreeMap::new();
    let mut stack = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        if b <= 21 {
            i += 1;
            let op = if b == 12 {
                let n = *data.get(i).ok_or_else(|| err("truncated DICT op"))?;
                i += 1;
                1200 + n as u16
            } else {
                b as u16
            };
            values.insert(op, std::mem::take(&mut stack));
        } else if b == 30 {
            // Real: skip nibble stream, unused in this font's needed keys.
            i += 1;
            while i < data.len() {
                let n = data[i];
                i += 1;
                if n & 0x0F == 0x0F || n >> 4 == 0x0F {
                    break;
                }
            }
            stack.push(0);
        } else {
            stack.push(cff_int(data, &mut i)?);
        }
    }
    Ok(Dict { values })
}

impl Dict {
    fn get1(&self, op: u16) -> Option<i32> {
        self.values.get(&op).and_then(|v| v.first()).copied()
    }
    fn get2(&self, op: u16) -> Option<(i32, i32)> {
        let v = self.values.get(&op)?;
        (v.len() >= 2).then_some((v[0], v[1]))
    }
}

enum PathOp {
    Move(i32, i32),
    Line(i32, i32),
    Curve(i32, i32, i32, i32, i32, i32),
    Close,
}

fn parse_cff(data: &[u8]) -> Result<Vec<Vec<PathOp>>, Error> {
    let r = Reader { d: data };
    let major = r.u8(0)?;
    if major != 1 {
        return Err(err(format!("unsupported CFF version {major}")));
    }
    let hdr = r.u8(2)? as usize;
    let (_names, o1) = parse_index(data, hdr)?;
    let (top_idx, o2) = parse_index(data, o1)?;
    let (_strings, _o3) = parse_index(data, o2)?;
    let (global_subrs, _) = parse_index(data, _o3)?;
    let top = parse_dict(
        top_idx
            .data
            .first()
            .copied()
            .ok_or_else(|| err("empty Top DICT"))?,
    )?;
    let char_off = top.get1(17).ok_or_else(|| err("no CharStrings"))? as usize;
    let (priv_size, priv_off) = top.get2(18).ok_or_else(|| err("no Private DICT"))?;
    let priv_off = priv_off as usize;
    let priv_size = priv_size as usize;
    let priv_bytes = r.at(priv_off, priv_size)?;
    let private = parse_dict(priv_bytes)?;
    let default_w = private.get1(20).unwrap_or(0);
    let nominal_w = private.get1(21).unwrap_or(0);
    let local_subrs = if let Some(rel) = private.get1(19) {
        let at = priv_off + rel as usize;
        parse_index(data, at)?.0
    } else {
        Index { data: Vec::new() }
    };
    let (charstrings, _) = parse_index(data, char_off)?;
    let mut out = Vec::with_capacity(charstrings.data.len());
    for cs in &charstrings.data {
        out.push(interpret_cs(
            cs,
            &local_subrs.data,
            &global_subrs.data,
            default_w,
            nominal_w,
        )?);
    }
    Ok(out)
}

fn subr_bias(n: usize) -> i32 {
    if n < 1240 {
        107
    } else if n < 33900 {
        1131
    } else {
        32768
    }
}

fn t2_number(data: &[u8], i: &mut usize) -> Result<i32, Error> {
    let b = *data.get(*i).ok_or_else(|| err("truncated Type 2 number"))?;
    if b == 255 {
        *i += 1;
        let mut v = 0u32;
        for _ in 0..4 {
            v = (v << 8) | *data.get(*i).ok_or_else(|| err("truncated Type 2 16.16"))? as u32;
            *i += 1;
        }
        // 16.16, round to nearest int.
        Ok(((v as i32) + 0x8000) >> 16)
    } else if b == 28 {
        // 28 is a charstring shortint; cff_int also handles it, but 255 must not go there.
        cff_int(data, i)
    } else if b >= 32 {
        cff_int(data, i)
    } else {
        Err(err(format!("not a Type 2 number: {b}")))
    }
}

#[allow(clippy::too_many_arguments)]
fn interpret_cs(
    cs: &[u8],
    local: &[&[u8]],
    global: &[&[u8]],
    default_w: i32,
    nominal_w: i32,
) -> Result<Vec<PathOp>, Error> {
    let mut out = Vec::new();
    let mut stack = Vec::new();
    let mut x = 0i32;
    let mut y = 0i32;
    let mut first = true;
    let mut _width = default_w;
    fn take_width(
        first: &mut bool,
        stack: &mut Vec<i32>,
        need: usize,
        nominal_w: i32,
        width: &mut i32,
    ) {
        if *first && stack.len() > need {
            *width = nominal_w + stack.remove(0);
        }
        *first = false;
    }
    #[allow(clippy::too_many_arguments)]
    fn go(
        data: &[u8],
        local: &[&[u8]],
        global: &[&[u8]],
        stack: &mut Vec<i32>,
        out: &mut Vec<PathOp>,
        x: &mut i32,
        y: &mut i32,
        first: &mut bool,
        width: &mut i32,
        nominal_w: i32,
    ) -> Result<(), Error> {
        let mut i = 0;
        while i < data.len() {
            let b = data[i];
            if b == 28 || b == 255 || b >= 32 {
                stack.push(t2_number(data, &mut i)?);
                continue;
            }
            i += 1;
            match b {
                11 => return Ok(()), // return
                14 => {
                    // endchar
                    if *first && !stack.is_empty() {
                        *width = nominal_w + stack.remove(0);
                    }
                    *first = false;
                    return Ok(());
                }
                10 | 29 => {
                    let n = stack.pop().ok_or_else(|| err("callsubr underflow"))?;
                    let (pool, name) = if b == 10 {
                        (local, "subr")
                    } else {
                        (global, "gsubr")
                    };
                    let idx = (n + subr_bias(pool.len())) as usize;
                    let sub = *pool
                        .get(idx)
                        .ok_or_else(|| err(format!("bad {name} {idx}")))?;
                    go(
                        sub, local, global, stack, out, x, y, first, width, nominal_w,
                    )?;
                }
                21 => {
                    // rmoveto
                    take_width(first, stack, 2, nominal_w, width);
                    if stack.len() < 2 {
                        return Err(err("rmoveto args"));
                    }
                    let dy = stack.pop().unwrap();
                    let dx = stack.pop().unwrap();
                    *x += dx;
                    *y += dy;
                    out.push(PathOp::Move(*x, *y));
                    stack.clear();
                }
                22 => {
                    take_width(first, stack, 1, nominal_w, width);
                    let dx = stack.pop().ok_or_else(|| err("hmoveto args"))?;
                    *x += dx;
                    out.push(PathOp::Move(*x, *y));
                    stack.clear();
                }
                4 => {
                    take_width(first, stack, 1, nominal_w, width);
                    let dy = stack.pop().ok_or_else(|| err("vmoveto args"))?;
                    *y += dy;
                    out.push(PathOp::Move(*x, *y));
                    stack.clear();
                }
                5 => {
                    // rlineto {dx dy}+
                    if !stack.len().is_multiple_of(2) {
                        return Err(err("rlineto args"));
                    }
                    let pts: Vec<_> = std::mem::take(stack);
                    for c in pts.chunks(2) {
                        *x += c[0];
                        *y += c[1];
                        out.push(PathOp::Line(*x, *y));
                    }
                }
                6 => {
                    // hlineto
                    let pts: Vec<_> = std::mem::take(stack);
                    let mut hor = true;
                    for v in pts {
                        if hor {
                            *x += v;
                        } else {
                            *y += v;
                        }
                        out.push(PathOp::Line(*x, *y));
                        hor = !hor;
                    }
                }
                7 => {
                    let pts: Vec<_> = std::mem::take(stack);
                    let mut ver = true;
                    for v in pts {
                        if ver {
                            *y += v;
                        } else {
                            *x += v;
                        }
                        out.push(PathOp::Line(*x, *y));
                        ver = !ver;
                    }
                }
                8 => {
                    // rrcurveto
                    if !stack.len().is_multiple_of(6) {
                        return Err(err("rrcurveto args"));
                    }
                    let pts: Vec<_> = std::mem::take(stack);
                    for c in pts.chunks(6) {
                        let (dxa, dya, dxb, dyb, dxc, dyc) = (c[0], c[1], c[2], c[3], c[4], c[5]);
                        let (x1, y1) = (*x + dxa, *y + dya);
                        let (x2, y2) = (x1 + dxb, y1 + dyb);
                        *x = x2 + dxc;
                        *y = y2 + dyc;
                        out.push(PathOp::Curve(x1, y1, x2, y2, *x, *y));
                    }
                }
                27 => {
                    // hhcurveto: dy1? {dxa dxb dyb dxc}+
                    let pts: Vec<_> = std::mem::take(stack);
                    let mut rest = &pts[..];
                    if !rest.len().is_multiple_of(4) && !rest.is_empty() {
                        *y += rest[0];
                        rest = &rest[1..];
                    }
                    if !rest.len().is_multiple_of(4) {
                        return Err(err("hhcurveto args"));
                    }
                    for c in rest.chunks(4) {
                        let (x1, y1) = (*x + c[0], *y);
                        let (x2, y2) = (x1 + c[1], y1 + c[2]);
                        *x = x2 + c[3];
                        *y = y2;
                        out.push(PathOp::Curve(x1, y1, x2, y2, *x, *y));
                    }
                }
                26 => {
                    // vvcurveto: dx1? {dya dxb dyb dyc}+
                    let pts: Vec<_> = std::mem::take(stack);
                    let mut rest = &pts[..];
                    if !rest.len().is_multiple_of(4) && !rest.is_empty() {
                        *x += rest[0];
                        rest = &rest[1..];
                    }
                    if !rest.len().is_multiple_of(4) {
                        return Err(err("vvcurveto args"));
                    }
                    for c in rest.chunks(4) {
                        let (x1, y1) = (*x, *y + c[0]);
                        let (x2, y2) = (x1 + c[1], y1 + c[2]);
                        *x = x2;
                        *y = y2 + c[3];
                        out.push(PathOp::Curve(x1, y1, x2, y2, *x, *y));
                    }
                }
                31 => {
                    // hvcurveto
                    hv_vh(stack, out, x, y, true)?;
                }
                30 => {
                    vh_or_hv(stack, out, x, y, false)?;
                }
                // close is implicit; some fonts use 9 (closepath is Type 1 only)
                12 => {
                    let n = *data.get(i).ok_or_else(|| err("truncated escape"))?;
                    return Err(err(format!("unsupported Type 2 escape 12 {n}")));
                }
                other => return Err(err(format!("unsupported Type 2 op {other}"))),
            }
        }
        Ok(())
    }
    go(
        cs,
        local,
        global,
        &mut stack,
        &mut out,
        &mut x,
        &mut y,
        &mut first,
        &mut _width,
        nominal_w,
    )?;
    // Close any open contour for winding.
    if !out.is_empty() && !matches!(out.last(), Some(PathOp::Close)) {
        out.push(PathOp::Close);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn hv_vh(
    stack: &mut Vec<i32>,
    out: &mut Vec<PathOp>,
    x: &mut i32,
    y: &mut i32,
    start_hv: bool,
) -> Result<(), Error> {
    // hvcurveto if start_hv, else vhcurveto. See Adobe TN #5177.
    let pts: Vec<i32> = std::mem::take(stack);
    if pts.len() < 4 {
        return Err(err("hv/vhcurveto args"));
    }
    let extra = if pts.len() % 4 == 1 {
        Some(pts[pts.len() - 1])
    } else if pts.len().is_multiple_of(4) {
        None
    } else {
        return Err(err("hv/vhcurveto args"));
    };
    let core = if extra.is_some() {
        &pts[..pts.len() - 1]
    } else {
        &pts[..]
    };
    let mut hv = start_hv;
    let ncurves = core.len() / 4;
    for (ci, c) in core.chunks(4).enumerate() {
        let last = ci + 1 == ncurves;
        if hv {
            // dx1 dx2 dy2 dy3 [dxf]
            let (x1, y1) = (*x + c[0], *y);
            let (x2, y2) = (x1 + c[1], y1 + c[2]);
            *x = x2 + if last { extra.unwrap_or(0) } else { 0 };
            *y = y2 + c[3];
            out.push(PathOp::Curve(x1, y1, x2, y2, *x, *y));
        } else {
            // dy1 dx2 dy2 dx3 [dyf]
            let (x1, y1) = (*x, *y + c[0]);
            let (x2, y2) = (x1 + c[1], y1 + c[2]);
            *x = x2 + c[3];
            *y = y2 + if last { extra.unwrap_or(0) } else { 0 };
            out.push(PathOp::Curve(x1, y1, x2, y2, *x, *y));
        }
        hv = !hv;
    }
    Ok(())
}

// typo: I referenced vh_or_hv but defined hv_vh only. Fix by alias.
#[allow(clippy::too_many_arguments)]
fn vh_or_hv(
    stack: &mut Vec<i32>,
    out: &mut Vec<PathOp>,
    x: &mut i32,
    y: &mut i32,
    start_hv: bool,
) -> Result<(), Error> {
    hv_vh(stack, out, x, y, start_hv)
}

fn flatten(ops: &[PathOp]) -> Vec<Vec<(i16, i16)>> {
    let mut contours = Vec::new();
    let mut cur = Vec::new();
    let mut px = 0.0f64;
    let mut py = 0.0f64;
    let tol = 0.4;
    let push = |cur: &mut Vec<(i16, i16)>, x: f64, y: f64| {
        let p = (x.round() as i16, y.round() as i16);
        if cur.last() != Some(&p) {
            cur.push(p);
        }
    };
    for op in ops {
        match *op {
            PathOp::Move(x, y) => {
                if cur.len() >= 3 {
                    contours.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                px = x as f64;
                py = y as f64;
                push(&mut cur, px, py);
            }
            PathOp::Line(x, y) => {
                px = x as f64;
                py = y as f64;
                push(&mut cur, px, py);
            }
            PathOp::Curve(x1, y1, x2, y2, x, y) => {
                flatten_cubic(
                    &mut cur,
                    (px, py),
                    (x1 as f64, y1 as f64),
                    (x2 as f64, y2 as f64),
                    (x as f64, y as f64),
                    tol,
                    0,
                );
                px = x as f64;
                py = y as f64;
            }
            PathOp::Close => {
                if cur.len() >= 3 {
                    // Drop a closing point that repeats the start.
                    if cur.first() == cur.last() && cur.len() > 3 {
                        cur.pop();
                    }
                    contours.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
            }
        }
    }
    if cur.len() >= 3 {
        contours.push(cur);
    }
    contours
}

fn flatten_cubic(
    out: &mut Vec<(i16, i16)>,
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    p3: (f64, f64),
    tol: f64,
    depth: u8,
) {
    let dev = |p: (f64, f64)| {
        // Distance of p from the chord p0–p3.
        let (dx, dy) = (p3.0 - p0.0, p3.1 - p0.1);
        let len2 = dx * dx + dy * dy;
        if len2 < 1e-9 {
            let (ex, ey) = (p.0 - p0.0, p.1 - p0.1);
            (ex * ex + ey * ey).sqrt()
        } else {
            let t = ((p.0 - p0.0) * dx + (p.1 - p0.1) * dy) / len2;
            let qx = p0.0 + t * dx;
            let qy = p0.1 + t * dy;
            let (ex, ey) = (p.0 - qx, p.1 - qy);
            (ex * ex + ey * ey).sqrt()
        }
    };
    if depth < 10 && (dev(p1) > tol || dev(p2) > tol) {
        let m01 = ((p0.0 + p1.0) / 2.0, (p0.1 + p1.1) / 2.0);
        let m12 = ((p1.0 + p2.0) / 2.0, (p1.1 + p2.1) / 2.0);
        let m23 = ((p2.0 + p3.0) / 2.0, (p2.1 + p3.1) / 2.0);
        let m012 = ((m01.0 + m12.0) / 2.0, (m01.1 + m12.1) / 2.0);
        let m123 = ((m12.0 + m23.0) / 2.0, (m12.1 + m23.1) / 2.0);
        let mid = ((m012.0 + m123.0) / 2.0, (m012.1 + m123.1) / 2.0);
        flatten_cubic(out, p0, m01, m012, mid, tol, depth + 1);
        flatten_cubic(out, mid, m123, m23, p3, tol, depth + 1);
    } else {
        let p = (p3.0.round() as i16, p3.1.round() as i16);
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
}

// --- GPOS ---

fn parse_gpos(data: &[u8]) -> Result<Vec<(u16, u16, i16)>, Error> {
    let r = Reader { d: data };
    let major = r.u16(0)?;
    if major != 1 {
        return Err(err(format!("unsupported GPOS version {major}")));
    }
    let lookup_off = r.u16(8)? as usize;
    let count = r.u16(lookup_off)? as usize;
    let mut pairs = Vec::new();
    for i in 0..count {
        let lo = lookup_off + r.u16(lookup_off + 2 + i * 2)? as usize;
        parse_lookup(&r, lo, &mut pairs)?;
    }
    Ok(pairs)
}

fn parse_lookup(r: &Reader<'_>, off: usize, out: &mut Vec<(u16, u16, i16)>) -> Result<(), Error> {
    let mut typ = r.u16(off)?;
    let n = r.u16(off + 4)? as usize;
    let sub_base = off + 6;
    if typ == 9 {
        // Extension: each subtable is typ + offset (u32).
        for i in 0..n {
            let so = off + r.u16(off + 6 + i * 2)? as usize;
            typ = r.u16(so)?;
            let ext = so + r.u32(so + 4)? as usize;
            if typ == 2 {
                parse_pair_pos(r, ext, out)?;
            }
        }
        return Ok(());
    }
    if typ != 2 {
        return Ok(());
    }
    for i in 0..n {
        let so = off + r.u16(sub_base + i * 2)? as usize;
        parse_pair_pos(r, so, out)?;
    }
    Ok(())
}

fn parse_coverage(r: &Reader<'_>, off: usize) -> Result<Vec<u16>, Error> {
    match r.u16(off)? {
        1 => {
            let n = r.u16(off + 2)? as usize;
            let mut v = Vec::with_capacity(n);
            for i in 0..n {
                v.push(r.u16(off + 4 + i * 2)?);
            }
            Ok(v)
        }
        2 => {
            let n = r.u16(off + 2)? as usize;
            let mut v = Vec::new();
            for i in 0..n {
                let s = r.u16(off + 4 + i * 6)?;
                let e = r.u16(off + 6 + i * 6)?;
                let start_idx = r.u16(off + 8 + i * 6)?;
                for (k, g) in (s..=e).enumerate() {
                    let _ = start_idx + k as u16;
                    v.push(g);
                }
            }
            Ok(v)
        }
        o => Err(err(format!("bad Coverage format {o}"))),
    }
}

fn parse_class_def(r: &Reader<'_>, off: usize) -> Result<BTreeMap<u16, u16>, Error> {
    let mut m = BTreeMap::new();
    match r.u16(off)? {
        1 => {
            let start = r.u16(off + 2)?;
            let n = r.u16(off + 4)? as usize;
            for i in 0..n {
                m.insert(start + i as u16, r.u16(off + 6 + i * 2)?);
            }
        }
        2 => {
            let n = r.u16(off + 2)? as usize;
            for i in 0..n {
                let s = r.u16(off + 4 + i * 6)?;
                let e = r.u16(off + 6 + i * 6)?;
                let c = r.u16(off + 8 + i * 6)?;
                for g in s..=e {
                    m.insert(g, c);
                }
            }
        }
        o => return Err(err(format!("bad ClassDef format {o}"))),
    }
    Ok(m)
}

fn value_size(fmt: u16) -> usize {
    fmt.count_ones() as usize * 2
}

fn value_x_advance(r: &Reader<'_>, off: usize, fmt: u16) -> Result<i16, Error> {
    // Bits: XPlacement, YPlacement, XAdvance, YAdvance, ...
    let mut o = off;
    for bit in 0..8 {
        if fmt & (1 << bit) != 0 {
            if bit == 2 {
                return r.i16(o);
            }
            o += 2;
        }
    }
    Ok(0)
}

fn parse_pair_pos(r: &Reader<'_>, off: usize, out: &mut Vec<(u16, u16, i16)>) -> Result<(), Error> {
    let fmt = r.u16(off)?;
    if fmt != 2 {
        // Format 1 is not used by Fjord Sans; skip rather than fail.
        return Ok(());
    }
    let cov = parse_coverage(r, off + r.u16(off + 2)? as usize)?;
    let vf1 = r.u16(off + 4)?;
    let vf2 = r.u16(off + 6)?;
    let cd1 = parse_class_def(r, off + r.u16(off + 8)? as usize)?;
    let cd2 = parse_class_def(r, off + r.u16(off + 10)? as usize)?;
    let c1n = r.u16(off + 12)? as usize;
    let c2n = r.u16(off + 14)? as usize;
    let rec_sz = value_size(vf1) + value_size(vf2);
    let recs = off + 16;
    // Invert class defs.
    let mut class2: BTreeMap<u16, Vec<u16>> = BTreeMap::new();
    for (&g, &c) in &cd2 {
        class2.entry(c).or_default().push(g);
    }
    for (ci, &left) in cov.iter().enumerate() {
        let c1 = *cd1.get(&left).unwrap_or(&0) as usize;
        if c1 >= c1n {
            let _ = ci;
            continue;
        }
        let row = recs + c1 * c2n * rec_sz;
        for c2 in 0..c2n {
            let adv = value_x_advance(r, row + c2 * rec_sz, vf1)?;
            if adv == 0 {
                continue;
            }
            if c2 == 0 {
                // Class 0 is "everything not listed". Too many pairs to expand
                // without a glyph list; Fjord's class 0 columns for listed
                // seconds are empty (see build tests). Skip class-0 seconds.
                continue;
            }
            if let Some(rights) = class2.get(&(c2 as u16)) {
                for &right in rights {
                    out.push((left, right, adv));
                }
            }
        }
    }
    Ok(())
}

/// Emits a Rust source file with flattened outlines and kerning for each weight.
/// `weights` is a list of `(module_name, font)`, typically `thin`, `regular`, `bold`.
pub fn generate(weights: &[(&str, &Font)]) -> String {
    assert!(!weights.is_empty(), "at least one weight");
    let units = weights[0].1.units;
    let mut max_points = 0usize;
    let mut max_contours = 0usize;
    let mut s = String::from(
        "// SPDX-License-Identifier: Apache-2.0\n\
         // Auto-generated from assets/fonts/fjord-sans/FjordSans-*.otf. Do not edit.\n\n",
    );
    s.push_str(&format!("pub const UNITS: u16 = {units};\n"));
    for (name, font) in weights {
        if font.units != units {
            panic!(
                "Fjord Sans {name} has units {} (expected {units})",
                font.units
            );
        }
        s.push_str(&format!(
            "\npub mod {name} {{\n    use super::{{FjordGlyph, FjordContour}};\n"
        ));
        s.push_str(&generate_face(font, &mut max_points, &mut max_contours));
        s.push_str("}\n");
    }
    s.push_str(&format!("\npub const MAX_POINTS: usize = {max_points};\n"));
    s.push_str(&format!(
        "pub const MAX_CONTOURS: usize = {max_contours};\n"
    ));
    s
}

fn generate_face(font: &Font, max_points: &mut usize, max_contours: &mut usize) -> String {
    let mut s = String::from("    pub const GLYPHS: &[FjordGlyph] = &[\n");
    let mut contours = Vec::new();
    let mut xy = Vec::new();
    for (&ch, g) in &font.glyphs {
        let first = contours.len() as u16;
        let mut pts = 0usize;
        for c in &g.contours {
            contours.push((xy.len() as u32, c.len() as u16));
            pts += c.len();
            for &(x, y) in c {
                xy.push(x);
                xy.push(y);
            }
        }
        *max_points = (*max_points).max(pts);
        *max_contours = (*max_contours).max(g.contours.len());
        let esc = if ch == '\'' {
            "'\\''".to_string()
        } else if ch == '\\' {
            "'\\\\'".to_string()
        } else if ch == '"' {
            "'\"'".to_string()
        } else if ch.is_ascii_graphic() {
            format!("'{ch}'")
        } else {
            format!("'\\u{{{:04X}}}'", ch as u32)
        };
        s.push_str(&format!(
            "        FjordGlyph {{ ch: {esc}, advance: {}, first_contour: {first}, contour_count: {} }},\n",
            g.advance,
            g.contours.len()
        ));
    }
    s.push_str("    ];\n    pub const CONTOURS: &[FjordContour] = &[\n");
    for (first, count) in contours {
        s.push_str(&format!(
            "        FjordContour {{ first: {first}, count: {count} }},\n"
        ));
    }
    s.push_str("    ];\n    pub const XY: &[i16] = &[\n");
    for (i, v) in xy.iter().enumerate() {
        if i % 16 == 0 {
            s.push_str("        ");
        }
        s.push_str(&format!("{v},"));
        if i % 16 == 15 {
            s.push('\n');
        } else {
            s.push(' ');
        }
    }
    if xy.len() % 16 != 0 {
        s.push('\n');
    }
    s.push_str("    ];\n\n    // Packed (left << 16) | right, then XAdvance in font units.\n    pub const KERNS: &[(u32, i16)] = &[\n");
    for &(l, r, v) in &font.kerns {
        let key = (l as u32) << 16 | (r as u32);
        s.push_str(&format!("        ({key}, {v}),\n"));
    }
    s.push_str("    ];\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn otf(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/fonts/fjord-sans")
            .join(name)
    }

    fn font_named(name: &str) -> Font {
        let bytes = fs::read(otf(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn font() -> Font {
        font_named("FjordSans-Regular.otf")
    }

    #[test]
    fn parses_metrics_and_repertoire() {
        let f = font();
        assert_eq!(f.units, 1000);
        assert_eq!(f.glyphs.len(), 90);
        assert_eq!(f.glyphs[&'T'].advance, 616);
        assert_eq!(f.glyphs[&' '].advance, 250);
        assert!(f.glyphs[&' '].contours.is_empty());
        assert!(f.glyphs.contains_key(&'æ'));
        assert!(f.glyphs.contains_key(&'Å'));
        assert!(f.glyphs.contains_key(&'«'));
        assert!(!f.glyphs.contains_key(&'#'));
        assert!(!f.glyphs.contains_key(&'@'));
        assert!(!f.glyphs.contains_key(&'&'));
    }

    #[test]
    fn t_and_a_start_at_the_documented_points() {
        let f = font();
        let t0 = f.glyphs[&'T'].contours[0][0];
        assert_eq!(t0, (18, 642));
        let a0 = f.glyphs[&'a'].contours[0][0];
        assert_eq!(a0, (494, 9));
        // Counter of 'a' is a second contour.
        assert_eq!(f.glyphs[&'a'].contours.len(), 2);
        assert_eq!(f.glyphs[&'A'].contours.len(), 2);
    }

    #[test]
    fn gpos_class_kerning() {
        let f = font();
        let get = |l, r| {
            f.kerns
                .iter()
                .find(|&&(a, b, _)| a == l && b == r)
                .map(|&(_, _, v)| v)
        };
        assert_eq!(get('o', 'T'), Some(-70));
        assert_eq!(get('o', 'v'), Some(-15));
        assert_eq!(get('.', '\''), Some(-110));
        assert_eq!(get('\'', '.'), Some(-110));
        assert!(f.kerns.len() >= 500);
    }

    #[test]
    fn all_three_weights_share_the_repertoire() {
        let thin = font_named("FjordSans-Thin.otf");
        let regular = font();
        let bold = font_named("FjordSans-Bold.otf");
        assert_eq!(thin.units, 1000);
        assert_eq!(bold.units, 1000);
        let keys = |f: &Font| f.glyphs.keys().copied().collect::<Vec<_>>();
        assert_eq!(keys(&thin), keys(&regular));
        assert_eq!(keys(&bold), keys(&regular));
        assert_eq!(regular.glyphs.len(), 90);
        assert!(!thin.glyphs.contains_key(&'#'));
        assert!(!bold.glyphs.contains_key(&'@'));
        assert!(thin.kerns.len() >= 500 && bold.kerns.len() >= 500);
        // Weight cuts are actually different outlines, not copies.
        assert_ne!(thin.glyphs[&'T'].contours, regular.glyphs[&'T'].contours);
        assert_ne!(bold.glyphs[&'T'].contours, regular.glyphs[&'T'].contours);
        let src = generate(&[("thin", &thin), ("regular", &regular), ("bold", &bold)]);
        assert!(src.contains("pub mod thin"));
        assert!(src.contains("pub mod regular"));
        assert!(src.contains("pub mod bold"));
        assert!(src.contains("pub const MAX_POINTS"));
    }
}
