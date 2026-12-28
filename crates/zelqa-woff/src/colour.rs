// SPDX-License-Identifier: Apache-2.0
//! Signs with colours of their own, such as faces and flags: layers of outlines, flat or
//! going over from one colour to another, as the tables `COLR` and `CPAL` hold them.

use alloc::vec::Vec;

use zelqa_draw::{Fill, Ink, Matrix, Sheet, Spot, Stop, sin_cos};

use crate::font::{MOST_POINTS, PARTS, Point, Shape, flat, shape};
use crate::pairs::covered;
use crate::{Broken, Data};

/// How deep one part of a sign may hold another, and how many parts there may be in all.
const DEEPEST: u32 = 24;
const MOST_PARTS: u32 = 4000;
/// The largest a sign is drawn, in pixels each way.
const LARGEST: i32 = 1024;

/// A font of coloured signs, read where it lies.
#[derive(Debug, Clone, Copy)]
pub struct Signs<'a> {
    units: f32,
    letters: Data<'a>,
    loca: Data<'a>,
    far: bool,
    glyf: Data<'a>,
    colr: Data<'a>,
    cpal: Data<'a>,
    /// The list of those that several letters come to together.
    joined: Option<Data<'a>>,
}

/// A sign as pixels: how much they cover, red, green and blue, from the highest byte down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sign {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

impl<'a> Signs<'a> {
    /// Reads a TrueType file with coloured outlines.
    pub fn read(file: &'a [u8]) -> Result<Self, Broken> {
        let data = Data(file);
        let table = |tag: &[u8; 4]| {
            for n in 0..data.at(4)? {
                let entry = data.from(12 + 16 * n)?;
                if entry.part(0, 4)? == tag {
                    return Ok(Data(data.part(entry.far(8)?, entry.far(12)?)?));
                }
            }
            Err(Broken)
        };
        let head = table(b"head")?;
        let cmap = table(b"cmap")?;
        let mut letters = Err(Broken);
        for n in 0..cmap.at(2)? {
            let list = cmap.from(cmap.far(8 + 8 * n)?)?;
            if list.u16(0)? == 12 {
                letters = Ok(list);
            }
        }
        let units = f32::from(head.u16(18)?);
        if units < 16.0 {
            return Err(Broken);
        }
        Ok(Signs {
            units,
            letters: letters?,
            loca: table(b"loca")?,
            far: head.u16(50)? != 0,
            glyf: table(b"glyf")?,
            colr: table(b"COLR")?,
            cpal: table(b"CPAL")?,
            joined: table(b"GSUB").and_then(joined).ok(),
        })
    }

    /// The sign of one letter.
    pub fn glyph(&self, c: char) -> Option<u16> {
        let (c, list) = (c as u32, self.letters);
        let (mut low, mut high) = (0, list.far(12).ok()?);
        while low < high {
            let middle = (low + high) / 2;
            let at = 16 + 12 * middle;
            let (from, to) = (list.u32(at).ok()?, list.u32(at + 4).ok()?);
            if c < from {
                high = middle;
            } else if c > to {
                low = middle + 1;
            } else {
                return u16::try_from(list.u32(at + 8).ok()? + (c - from)).ok();
            }
        }
        None
    }

    /// The longest sign that `first` begins together with those of `rest`: how many of
    /// them it takes, and what it is.
    pub fn join(&self, first: u16, rest: &[u16]) -> Option<(usize, u16)> {
        let list = self.joined?;
        let find = || -> Result<Option<(usize, u16)>, Broken> {
            let Some(at) = covered(list.from(list.at(2)?)?, first)? else {
                return Ok(None);
            };
            let set = list.from(list.at(6 + 2 * at)?)?;
            let mut best = None;
            for n in 0..set.at(0)? {
                let one = set.from(set.at(2 + 2 * n)?)?;
                let more = one.at(2)?.checked_sub(1).ok_or(Broken)?;
                if more > rest.len() || best.is_some_and(|b: (usize, u16)| b.0 >= more) {
                    continue;
                }
                let mut same = true;
                for (k, glyph) in rest[..more].iter().enumerate() {
                    same &= one.u16(4 + 2 * k)? == *glyph;
                }
                if same {
                    best = Some((more, one.u16(0)?));
                }
            }
            Ok(best)
        };
        find().ok().flatten()
    }

    /// Draws a sign with its letters `size` pixels high, in a picture of `w` by `h` where
    /// its line is `line` pixels from the top.
    pub fn draw(&self, glyph: u16, size: f32, (w, h): (i32, i32), line: f32) -> Option<Sign> {
        let (w, h) = (w.clamp(1, LARGEST), h.clamp(1, LARGEST));
        let k = size / self.units;
        let mut painter = Painter {
            font: self,
            sheet: Sheet::new(w, h),
            left: MOST_PARTS,
        };
        painter
            .sign(glyph, Matrix([k, 0.0, 0.0, -k, 0.0, line]), None, 0)
            .ok()?;
        let Sheet { w, h, px } = painter.sheet;
        Some(Sign { w, h, px })
    }

    /// The outline of a glyph, in straight pieces, where `by` puts it.
    fn outline(&self, glyph: u16, by: Matrix) -> Result<Vec<Vec<Spot>>, Broken> {
        let mut out = Vec::new();
        self.pieces(glyph, by, 0, &mut out)?;
        Ok(out)
    }

    fn pieces(
        &self,
        glyph: u16,
        by: Matrix,
        depth: u32,
        out: &mut Vec<Vec<Spot>>,
    ) -> Result<(), Broken> {
        let at = |n: usize| match self.far {
            true => self.loca.far(4 * n),
            false => self.loca.at(2 * n).map(|v| 2 * v),
        };
        let n = usize::from(glyph);
        let (from, to) = (at(n)?, at(n + 1)?);
        let size = to.checked_sub(from).ok_or(Broken)?;
        if size == 0 || depth > 5 {
            return Ok(());
        }
        match shape(self.glyf.part(from, size)?)? {
            Shape::Empty => {}
            Shape::Points { points, ends } => {
                let mut from = 0;
                for end in ends {
                    let own = |p: &Point| ((p.x as f32, p.y as f32), p.on);
                    let own: Vec<_> = points[from..end].iter().map(own).collect();
                    let spots = |(x, y): (i32, i32)| by.at((x as f32 / PARTS, y as f32 / PARTS));
                    out.extend(flat(&own).map(|c| c.into_iter().map(spots).collect()));
                    from = end;
                }
            }
            Shape::Parts(parts) => {
                for part in parts {
                    let [a, b, c, d] = part.turn;
                    let own = Matrix([a, b, c, d, part.x as f32, part.y as f32]);
                    if out.iter().map(Vec::len).sum::<usize>() > MOST_POINTS {
                        return Err(Broken);
                    }
                    self.pieces(part.glyph, by.of(own), depth + 1, out)?;
                }
            }
        }
        Ok(())
    }

    /// A colour of the first palette, with `seen` of it to be seen.
    fn ink(&self, which: u16, seen: f32) -> Result<[u8; 4], Broken> {
        // The colour of the words around is black here.
        if which == 0xffff {
            return Ok([0, 0, 0, (seen * 255.0 + 0.5) as u8]);
        }
        let at = self.cpal.far(8)? + 4 * (self.cpal.at(12)? + usize::from(which));
        let part = |n: usize| self.cpal.u8(at + n);
        let seen = (f32::from(part(3)?) * seen.clamp(0.0, 1.0) + 0.5) as u8;
        Ok([part(2)?, part(1)?, part(0)?, seen])
    }

    fn stops(&self, line: Data<'_>) -> Result<Vec<Stop>, Broken> {
        let mut out = Vec::new();
        for n in 0..line.at(1)?.min(256) {
            let at = 3 + 6 * n;
            out.push(Stop {
                at: part(line, at)?,
                ink: self.ink(line.u16(at + 2)?, part(line, at + 4)?)?,
            });
        }
        out.sort_by(|a, b| a.at.total_cmp(&b.at));
        Ok(out)
    }

    /// Where the paint of a sign is, in a font of the newer kind.
    fn paint_of(&self, glyph: u16) -> Result<Option<usize>, Broken> {
        if self.colr.u16(0)? == 0 {
            return Ok(None);
        }
        let list = self.colr.far(14)?;
        if list == 0 {
            return Ok(None);
        }
        let (mut low, mut high) = (0, self.colr.far(list)?);
        while low < high {
            let middle = (low + high) / 2;
            let at = list + 4 + 6 * middle;
            match self.colr.u16(at)?.cmp(&glyph) {
                core::cmp::Ordering::Less => low = middle + 1,
                core::cmp::Ordering::Greater => high = middle,
                core::cmp::Ordering::Equal => {
                    return Ok(Some(list + self.colr.far(at + 2)?));
                }
            }
        }
        Ok(None)
    }

    /// The flat layers of a sign, in a font of the older kind: the outline and colour.
    fn layers_of(&self, glyph: u16) -> Result<Vec<(u16, u16)>, Broken> {
        let (list, layers) = (self.colr.far(4)?, self.colr.far(8)?);
        for n in 0..self.colr.at(2)? {
            let at = list + 6 * n;
            if self.colr.u16(at)? == glyph {
                let (first, count) = (self.colr.at(at + 2)?, self.colr.at(at + 4)?);
                let one = |n: usize| {
                    let at = layers + 4 * (first + n);
                    Ok((self.colr.u16(at)?, self.colr.u16(at + 2)?))
                };
                return (0..count).map(one).collect();
            }
        }
        Err(Broken)
    }
}

/// Where signs are that are written as several, the first such list that always counts.
fn joined(gsub: Data<'_>) -> Result<Data<'_>, Broken> {
    let lookups = gsub.from(gsub.at(8)?)?;
    for n in 0..lookups.at(0)? {
        let lookup = lookups.from(lookups.at(2 + 2 * n)?)?;
        let list = lookup.from(lookup.at(6)?)?;
        match lookup.u16(0)? {
            4 => return Ok(list),
            7 if list.u16(2)? == 4 => return list.from(list.far(4)?),
            _ => {}
        }
    }
    Err(Broken)
}

/// A number between -2 and 2.
fn part(data: Data<'_>, at: usize) -> Result<f32, Broken> {
    data.i16(at).map(|v| f32::from(v) / 16384.0)
}

/// Where a part further in is, from the start of the one that holds it.
fn further(data: Data<'_>, at: usize) -> Result<usize, Broken> {
    Ok(usize::from(data.u8(at)?) << 16 | data.at(at + 1)?)
}

struct Painter<'a> {
    font: &'a Signs<'a>,
    sheet: Sheet,
    left: u32,
}

impl Painter<'_> {
    fn sign(
        &mut self,
        glyph: u16,
        by: Matrix,
        within: Option<&[u8]>,
        depth: u32,
    ) -> Result<(), Broken> {
        if let Some(at) = self.font.paint_of(glyph)? {
            return self.paint(at, by, within, depth);
        }
        for (own, ink) in self.font.layers_of(glyph)? {
            let ink = Ink::Flat(self.font.ink(ink, 1.0)?);
            let lines = self.font.outline(own, by)?;
            self.sheet.fill(&lines, Fill::Round, &ink, 1.0, within);
        }
        Ok(())
    }

    /// What a paint fills with, if it is a colour or goes over from one to another.
    fn ink(&self, at: usize, by: Matrix) -> Result<Option<Ink>, Broken> {
        let p = self.font.colr.from(at)?;
        let kind = p.u8(0)?;
        let place = |n: usize| -> Result<Spot, Broken> {
            Ok((f32::from(p.i16(n)?), f32::from(p.i16(n + 2)?)))
        };
        if matches!(kind, 2 | 3) {
            let ink = self.font.ink(p.u16(1)?, part(p, 3)?)?;
            return Ok(Some(Ink::Flat(ink)));
        }
        if !(4..=9).contains(&kind) {
            return Ok(None);
        }
        let stops = self.font.stops(p.from(further(p, 1)?)?)?;
        let last = stops.last().map_or([0; 4], |s| s.ink);
        let Some(to) = by.undone() else {
            return Ok(Some(Ink::Flat(last)));
        };
        Ok(Some(match kind {
            4 | 5 => {
                let (from, till, side) = (place(4)?, place(8)?, place(12)?);
                // It goes over straight across the line from the first to the third.
                let (dx, dy) = (till.0 - from.0, till.1 - from.1);
                let (sx, sy) = (from.1 - side.1, side.0 - from.0);
                let long = sx * sx + sy * sy;
                if long == 0.0 || (dx, dy) == (0.0, 0.0) {
                    return Ok(Some(Ink::Flat(last)));
                }
                let part = (dx * sx + dy * sy) / long;
                Ink::Along {
                    from,
                    till: (from.0 + sx * part, from.1 + sy * part),
                    stops,
                    to,
                }
            }
            6 | 7 => {
                let (inner, middle) = (place(4)?, place(10)?);
                Ink::Out {
                    middle,
                    far: f32::from(p.u16(14)?),
                    inner: (inner, f32::from(p.u16(8)?)),
                    stops,
                    to,
                }
            }
            // Round a middle: the colour halfway stands for all.
            _ => Ink::Flat(stops.get(stops.len() / 2).map_or([0; 4], |s| s.ink)),
        }))
    }

    /// How a paint moves what is in it, and where that is.
    fn moved(&self, at: usize) -> Result<Option<(Matrix, usize)>, Broken> {
        let p = self.font.colr.from(at)?;
        let kind = p.u8(0)?;
        if !(12..=31).contains(&kind) {
            return Ok(None);
        }
        let inner = at + further(p, 1)?;
        let far = |n: usize| p.i16(n).map(f32::from);
        // About a middle of its own, or about where all begins.
        let about = |m: Matrix, n: usize| -> Result<Matrix, Broken> {
            let (x, y) = (far(n)?, far(n + 2)?);
            Ok(Matrix::moved(x, y).of(m).of(Matrix::moved(-x, -y)))
        };
        let leans = |n: usize| -> Result<Matrix, Broken> {
            let slope = |angle: f32| {
                let (sin, cos) = sin_cos(angle * 180.0);
                if cos.abs() < 0.001 { 0.0 } else { sin / cos }
            };
            let (x, y) = (slope(part(p, n)?), slope(part(p, n + 2)?));
            Ok(Matrix([1.0, y, -x, 1.0, 0.0, 0.0]))
        };
        let m = match kind {
            12 | 13 => {
                let t = p.from(further(p, 4)?)?;
                let mut m = [0.0; 6];
                for (n, v) in m.iter_mut().enumerate() {
                    *v = t.u32(4 * n)? as i32 as f32 / 65_536.0;
                }
                Matrix(m)
            }
            14 | 15 => Matrix::moved(far(4)?, far(6)?),
            16 | 17 => Matrix::scaled(part(p, 4)?, part(p, 6)?),
            18 | 19 => about(Matrix::scaled(part(p, 4)?, part(p, 6)?), 8)?,
            20 | 21 => Matrix::scaled(part(p, 4)?, part(p, 4)?),
            22 | 23 => about(Matrix::scaled(part(p, 4)?, part(p, 4)?), 6)?,
            24 | 25 => Matrix::turned(part(p, 4)? * 180.0),
            26 | 27 => about(Matrix::turned(part(p, 4)? * 180.0), 6)?,
            28 | 29 => leans(4)?,
            _ => about(leans(4)?, 8)?,
        };
        Ok(Some((m, inner)))
    }

    fn paint(
        &mut self,
        at: usize,
        by: Matrix,
        within: Option<&[u8]>,
        depth: u32,
    ) -> Result<(), Broken> {
        self.left = self.left.checked_sub(1).ok_or(Broken)?;
        if depth > DEEPEST {
            return Err(Broken);
        }
        let p = self.font.colr.from(at)?;
        if let Some((m, inner)) = self.moved(at)? {
            return self.paint(inner, by.of(m), within, depth + 1);
        }
        if let Some(ink) = self.ink(at, by)? {
            let (w, h) = (self.sheet.w as f32, self.sheet.h as f32);
            let all = [Vec::from([(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)])];
            self.sheet.fill(&all, Fill::Round, &ink, 1.0, within);
            return Ok(());
        }
        match p.u8(0)? {
            1 => {
                let list = self.font.colr.far(18)?;
                let first = p.far(2)?;
                for n in first..first.saturating_add(usize::from(p.u8(1)?)) {
                    let own = list + self.font.colr.far(list + 4 + 4 * n)?;
                    self.paint(own, by, within, depth + 1)?;
                }
                Ok(())
            }
            10 => {
                let lines = self.font.outline(p.u16(4)?, by)?;
                // Most often it is filled with one ink, moved or not.
                let (mut inner, mut own) = (at + further(p, 1)?, by);
                for _ in 0..DEEPEST {
                    let Some((m, next)) = self.moved(inner)? else {
                        break;
                    };
                    (own, inner) = (own.of(m), next);
                }
                if let Some(ink) = self.ink(inner, own)? {
                    self.sheet.fill(&lines, Fill::Round, &ink, 1.0, within);
                    return Ok(());
                }
                let mask = self.sheet.mask(&lines, Fill::Round, within);
                self.paint(inner, own, Some(&mask), depth + 1)
            }
            11 => self.sign(p.u16(1)?, by, within, depth + 1),
            32 => {
                // What is laid over something else in another way than just over it.
                let (over, how) = (at + further(p, 1)?, p.u8(4)?);
                let under = at + further(p, 5)?;
                let new = || Sheet::new(self.sheet.w, self.sheet.h);
                let (whole, empty) = (new(), new());
                let whole = core::mem::replace(&mut self.sheet, whole);
                let done = self.paint(under, by, within, depth + 1);
                let mut below = core::mem::replace(&mut self.sheet, empty);
                let done = done.and_then(|()| self.paint(over, by, within, depth + 1));
                let above = core::mem::replace(&mut self.sheet, whole);
                done?;
                for (under, over) in below.px.iter_mut().zip(above.px) {
                    *under = laid(over, *under, how);
                }
                self.sheet.lay(&below, 1.0);
                Ok(())
            }
            _ => Err(Broken),
        }
    }
}

/// One pixel over another, both with their colours multiplied by their cover.
fn laid(over: u32, under: u32, how: u8) -> u32 {
    let of = |v: u32, n: u32| (v >> (8 * n) & 255) as f32 / 255.0;
    let (sa, ba) = (of(over, 3), of(under, 3));
    // How much of each is there with the ways that only say that.
    let parts = match how {
        0 => Some((0.0, 0.0)),
        1 => Some((1.0, 0.0)),
        2 => Some((0.0, 1.0)),
        3 => Some((1.0, 1.0 - sa)),
        4 => Some((1.0 - ba, 1.0)),
        5 => Some((ba, 0.0)),
        6 => Some((0.0, sa)),
        7 => Some((1.0 - ba, 0.0)),
        8 => Some((0.0, 1.0 - sa)),
        9 => Some((ba, 1.0 - sa)),
        10 => Some((1.0 - ba, sa)),
        11 => Some((1.0 - ba, 1.0 - sa)),
        12 => Some((1.0, 1.0)),
        _ => None,
    };
    let mut out = 0;
    for n in 0..4 {
        let (s, b) = (of(over, n), of(under, n));
        let v = match parts {
            Some((so, un)) => s * so + b * un,
            None if n == 3 => sa + ba - sa * ba,
            None => {
                let own = |v: f32, a: f32| if a > 0.0 { v / a } else { 0.0 };
                let mixed = mixed(own(s, sa), own(b, ba), how);
                s * (1.0 - ba) + b * (1.0 - sa) + sa * ba * mixed
            }
        };
        out |= ((v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32) << (8 * n);
    }
    out
}

/// What comes of one colour over another, part by part.
fn mixed(s: f32, b: f32, how: u8) -> f32 {
    let hard = |s: f32, b: f32| match s <= 0.5 {
        true => 2.0 * s * b,
        false => 1.0 - 2.0 * (1.0 - s) * (1.0 - b),
    };
    match how {
        13 => s + b - s * b,
        14 => hard(b, s),
        15 => s.min(b),
        16 => s.max(b),
        17 if b <= 0.0 => 0.0,
        17 if s >= 1.0 => 1.0,
        17 => (b / (1.0 - s)).min(1.0),
        18 if b >= 1.0 => 1.0,
        18 if s <= 0.0 => 0.0,
        18 => 1.0 - ((1.0 - b) / s).min(1.0),
        19 => hard(s, b),
        20 if s <= 0.5 => b - (1.0 - 2.0 * s) * b * (1.0 - b),
        20 => {
            let d = match b <= 0.25 {
                true => ((16.0 * b - 12.0) * b + 4.0) * b,
                false => zelqa_draw::sqrt(b),
            };
            b + (2.0 * s - 1.0) * (d - b)
        }
        21 => (s - b).abs(),
        22 => s + b - 2.0 * s * b,
        23 => s * b,
        // Those that take the shade of one and the light of the other are just laid over.
        _ => s,
    }
}
