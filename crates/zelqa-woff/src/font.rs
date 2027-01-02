// SPDX-License-Identifier: Apache-2.0
//! A font as it is held: which outline each letter has, and the outlines as points.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::cff::Strings;
use crate::glide::{Cut, Glide};
use crate::pairs::Pairs;
use crate::swaps::{Joins, joins, swaps};
use crate::unwrap::{Tables, parts, tables};
use crate::{Broken, Data, Stream};

/// The most points one outline may have.
pub const MOST_POINTS: usize = 20_000;
/// Outlines are given in this many parts of a font unit.
pub const PARTS: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
    /// On the outline, and not only something it bends towards.
    pub on: bool,
}

/// Another outline, moved and turned.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub glyph: u16,
    pub x: i32,
    pub y: i32,
    pub turn: [f32; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Empty,
    Points {
        points: Vec<Point>,
        /// Where each contour ends, one past its last point.
        ends: Vec<usize>,
    },
    Parts(Vec<Part>),
}

#[derive(Debug)]
enum Outlines {
    Shapes(Vec<Shape>),
    Strings(Strings),
}

/// A closed line of straight pieces, in [`PARTS`] of a font unit.
pub type Contour = Vec<(i32, i32)>;

/// A font a page brought along.
#[derive(Debug)]
pub struct Font {
    units: u16,
    outlines: Outlines,
    widths: Vec<u16>,
    /// The letters in order, each with its outline.
    letters: Vec<(u32, u16)>,
    pairs: Pairs,
    glide: Option<Glide>,
    swaps: Vec<u8>,
    /// How far its lines go over and under the one the letters stand on, and the room
    /// between them, in its units, and how high its small letters are.
    tall: [i16; 4],
    /// How wide its letters are, taken together, and the widest there may be.
    broad: [i16; 2],
}

/// What the font says of its lines: where it has a flag for it, that of `OS/2`.
fn tall(tables: &Tables) -> [i16; 4] {
    let three = |table: Data<'_>, at: usize| {
        let one = |n: usize| table.u16(at + 2 * n).ok().map(|v| v as i16);
        Some([one(0)?, one(1)?.saturating_neg(), one(2)?.max(0), 0])
    };
    let own = tables.need(b"OS/2").ok();
    let typed = own.and_then(|t| three(t, 68));
    let flagged = tables.need(b"OS/2").and_then(|t| t.u16(62));
    let plain = tables.need(b"hhea").ok().and_then(|t| three(t, 4));
    let small = own.filter(|t| t.u16(0).is_ok_and(|version| version > 1));
    let small = small.and_then(|t| t.u16(86).ok()).map_or(0, |v| v as i16);
    let mut all = match (typed, plain) {
        (Some(typed), _) if flagged.is_ok_and(|f| f & 1 << 7 != 0) => typed,
        (_, Some(plain)) if plain[0] != 0 || plain[1] != 0 => plain,
        (Some(typed), _) => typed,
        _ => [0; 4],
    };
    all[3] = small.max(0);
    all
}

impl Font {
    /// Reads a WOFF2, WOFF, TrueType or OpenType file.
    pub fn read(file: &[u8]) -> Result<Self, Broken> {
        let mut tables = tables(file)?;
        let head = tables.need(b"head")?;
        let units = head.u16(18)?;
        if !(16..=16_384).contains(&units) {
            return Err(Broken);
        }
        let count = tables.need(b"maxp")?.at(4)?;
        let outlines = match tables.shapes.take() {
            Some(shapes) => Outlines::Shapes(shapes),
            None => match tables.get(b"CFF ") {
                Some(cff) => Outlines::Strings(Strings::read(cff)?),
                None => Outlines::Shapes(shapes(&tables, count)?),
            },
        };
        let letters = letters(tables.need(b"cmap")?, count)?;
        let glide = tables
            .get(b"fvar")
            .and_then(|fvar| Glide::read(fvar, tables.get(b"avar"), tables.get(b"gvar")));
        Ok(Font {
            units,
            widths: widths(&tables, count)?,
            outlines,
            letters,
            pairs: Pairs::read(
                tables.get(b"GPOS"),
                tables.get(b"kern"),
                tables.get(b"GDEF"),
            ),
            glide,
            swaps: tables.get(b"GSUB").map_or(Vec::new(), <[u8]>::to_vec),
            tall: tall(&tables),
            broad: {
                let own = tables.need(b"OS/2").and_then(|t| t.u16(2));
                let box_of = |at: usize| tables.need(b"head").and_then(|t| t.u16(at));
                let wide = |v: u16| v as i16;
                let (from, to) = (box_of(36).map_or(0, wide), box_of(40).map_or(0, wide));
                [own.map_or(0, wide), to.saturating_sub(from)]
            },
        })
    }

    /// How far a line of its letters goes over and under where they stand, and the room it
    /// wants to the next, as parts of their size, and how high the small letters are, or 0
    /// where it does not say that. `None` when it says nothing of lines.
    pub fn tall(&self) -> Option<[f32; 4]> {
        let all = self.tall.map(|v| f32::from(v) / f32::from(self.units));
        (all[0] + all[1] > 0.1 && all[0] < 4.0 && all[1] < 4.0).then_some(all)
    }

    /// How wide its letters are, taken together, and the widest there may be, as parts of
    /// their size.
    pub fn broad(&self) -> Option<[f32; 2]> {
        let all = self.broad.map(|v| f32::from(v) / f32::from(self.units));
        (all[0] > 0.05 && all[1] > 0.05 && all[1] < 20.0).then_some(all)
    }

    pub fn units(&self) -> u16 {
        self.units
    }

    /// The lightest and the heaviest weight, when it glides between them.
    pub fn weights(&self) -> Option<(u16, u16)> {
        let (low, _, high) = self.glide.as_ref()?.ends(*b"wght")?;
        Some((low as u16, high as u16))
    }

    /// The least, own and greatest value of a way it glides.
    pub fn ends(&self, tag: [u8; 4]) -> Option<(f32, f32, f32)> {
        self.glide.as_ref()?.ends(tag)
    }

    /// Where a cut is on each of the ways it glides.
    pub fn places(&self, cut: &Cut) -> Vec<f32> {
        self.glide.as_ref().map_or(Vec::new(), |g| g.places(cut))
    }

    pub fn glyph(&self, c: char) -> Option<u16> {
        let at = self.letters.binary_search_by_key(&(c as u32), |l| l.0);
        at.ok().map(|at| self.letters[at].1)
    }

    /// The outlines that stand for others at these places.
    pub fn swaps(&self, places: &[f32]) -> BTreeMap<u16, u16> {
        swaps(&self.swaps, places)
    }

    /// The outlines that are drawn as one.
    pub fn joins(&self) -> Joins {
        joins(&self.swaps)
    }

    /// How much closer, in font units, two outlines stand.
    pub fn pair(&self, left: u16, right: u16, places: &[f32]) -> f32 {
        self.pairs.between(left, right, places)
    }

    /// The outline of `glyph` at these places, and how wide it is, in [`PARTS`] of a unit.
    pub fn outline(&self, glyph: u16, places: &[f32]) -> (Vec<Contour>, i32) {
        let at = usize::from(glyph).min(self.widths.len() - 1);
        let mut wide = f32::from(self.widths[at]);
        let mut out = Vec::new();
        match &self.outlines {
            Outlines::Strings(strings) => strings.draw(glyph, &mut out),
            Outlines::Shapes(_) => {
                let mut left = MOST_POINTS;
                let whole = [1.0, 0.0, 0.0, 1.0];
                wide += self.draw(glyph, places, (0.0, 0.0, whole), 0, &mut left, &mut out);
            }
        }
        (out, (wide * PARTS) as i32)
    }

    /// Draws one outline of points. Gives how much wider the weight makes it.
    fn draw(
        &self,
        glyph: u16,
        places: &[f32],
        place: (f32, f32, [f32; 4]),
        depth: u8,
        left: &mut usize,
        out: &mut Vec<Contour>,
    ) -> f32 {
        let Outlines::Shapes(shapes) = &self.outlines else {
            return 0.0;
        };
        let Some(shape) = shapes.get(usize::from(glyph)).filter(|_| depth < 6) else {
            return 0.0;
        };
        let (x, y, turn) = place;
        let put = |p: (f32, f32)| {
            (
                x + p.0 * turn[0] + p.1 * turn[2],
                y + p.0 * turn[1] + p.1 * turn[3],
            )
        };
        let steps = |count: usize, points: &[Point], ends: &[usize]| {
            let glide = self.glide.as_ref()?;
            glide.steps(glyph, places, count, points, ends)
        };
        let wider = |steps: &Option<Vec<(f32, f32)>>, n: usize| {
            steps.as_ref().map_or(0.0, |s| s[n + 1].0 - s[n].0)
        };
        match shape {
            Shape::Empty => wider(&steps(0, &[], &[]), 0),
            Shape::Points { points, ends } => {
                if *left < points.len() {
                    return 0.0;
                }
                *left -= points.len();
                let steps = steps(points.len(), points, ends);
                let mut from = 0;
                for &end in ends {
                    let end = end.min(points.len());
                    let own = points[from..end].iter().enumerate().map(|(n, p)| {
                        let (dx, dy) = steps.as_ref().map_or((0.0, 0.0), |s| s[from + n]);
                        (put((p.x as f32 + dx, p.y as f32 + dy)), p.on)
                    });
                    let own: Vec<_> = own.collect();
                    out.extend(flat(&own));
                    from = end;
                }
                wider(&steps, points.len())
            }
            Shape::Parts(parts) => {
                let steps = steps(parts.len(), &[], &[]);
                for (n, part) in parts.iter().enumerate() {
                    let (dx, dy) = steps.as_ref().map_or((0.0, 0.0), |s| s[n]);
                    let (px, py) = put((part.x as f32 + dx, part.y as f32 + dy));
                    let t = part.turn;
                    let both = [
                        t[0] * turn[0] + t[1] * turn[2],
                        t[0] * turn[1] + t[1] * turn[3],
                        t[2] * turn[0] + t[3] * turn[2],
                        t[2] * turn[1] + t[3] * turn[3],
                    ];
                    self.draw(part.glyph, places, (px, py, both), depth + 1, left, out);
                }
                wider(&steps, parts.len())
            }
        }
    }
}

fn whole(p: (f32, f32)) -> (i32, i32) {
    let one = |v: f32| (v * PARTS).clamp(-1e8, 1e8) as i32;
    (one(p.0), one(p.1))
}

/// How many straight pieces a bend that goes `off` from the straight is drawn in.
pub fn pieces(off: (f32, f32)) -> usize {
    let size = |v: f32| if v < 0.0 { -v } else { v };
    let off = size(off.0) + size(off.1);
    // A quarter of a unit from the true line is never seen.
    (1..24).find(|&n| (n * n) as f32 * 2.0 >= off).unwrap_or(24)
}

/// A contour with bends as one of straight pieces.
pub(crate) fn flat(points: &[((f32, f32), bool)]) -> Option<Contour> {
    if points.len() < 2 {
        return None;
    }
    let between = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    // It begins on the outline: at a point, or between two that are not on it.
    let first = points.iter().position(|p| p.1);
    let begin = match first {
        Some(at) => points[at].0,
        None => between(points[0].0, points[points.len() - 1].0),
    };
    let mut out = Vec::with_capacity(points.len() * 3);
    out.push(whole(begin));
    let (mut now, mut bend) = (begin, None);
    let from = first.map_or(0, |at| at + 1);
    let mut go = |now: &mut (f32, f32), bend: Option<(f32, f32)>, to: (f32, f32)| {
        if let Some(by) = bend {
            let count = pieces((now.0 - 2.0 * by.0 + to.0, now.1 - 2.0 * by.1 + to.1));
            for n in 1..count {
                let t = n as f32 / count as f32;
                let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
                out.push(whole((
                    a * now.0 + b * by.0 + c * to.0,
                    a * now.1 + b * by.1 + c * to.1,
                )));
            }
        }
        out.push(whole(to));
        *now = to;
    };
    let count = points.len() - usize::from(first.is_some());
    for n in 0..count {
        let (at, on) = points[(from + n) % points.len()];
        match (on, bend) {
            (true, _) => go(&mut now, bend.take(), at),
            (false, None) => bend = Some(at),
            (false, Some(by)) => {
                go(&mut now, Some(by), between(by, at));
                bend = Some(at);
            }
        }
    }
    if let Some(by) = bend {
        go(&mut now, Some(by), begin);
    }
    Some(out)
}

fn widths(tables: &Tables, count: usize) -> Result<Vec<u16>, Broken> {
    let said = tables.need(b"hhea")?.at(34)?.min(count);
    let table = tables.need(b"hmtx")?;
    let step = if tables.short_widths { 2 } else { 4 };
    let out: Result<Vec<u16>, Broken> = (0..said).map(|n| table.u16(n * step)).collect();
    // Those that follow are as wide as the last.
    out.and_then(|o| if o.is_empty() { Err(Broken) } else { Ok(o) })
}

/// The outlines of a TrueType font.
fn shapes(tables: &Tables, count: usize) -> Result<Vec<Shape>, Broken> {
    let far = tables.need(b"head")?.u16(50)? != 0;
    let (loca, glyf) = (tables.need(b"loca")?, tables.need(b"glyf")?);
    let at = |n: usize| {
        if far {
            loca.far(4 * n)
        } else {
            loca.at(2 * n).map(|v| 2 * v)
        }
    };
    let mut out = Vec::with_capacity(count);
    for n in 0..count {
        let (from, to) = (at(n)?, at(n + 1)?);
        let size = to.checked_sub(from).ok_or(Broken)?;
        out.push(if size == 0 {
            Shape::Empty
        } else {
            shape(glyf.part(from, size)?)?
        });
    }
    Ok(out)
}

pub(crate) fn shape(data: &[u8]) -> Result<Shape, Broken> {
    let mut from = Stream::new(data);
    let contours = from.i16()?;
    from.take(8)?;
    if contours < 0 {
        return Ok(Shape::Parts(parts(&mut from)?.0));
    }
    let mut ends = Vec::with_capacity(contours as usize);
    for _ in 0..contours {
        let end = usize::from(from.u16()?) + 1;
        if ends.last().is_some_and(|&e| e > end) {
            return Err(Broken);
        }
        ends.push(end);
    }
    let count = ends.last().copied().unwrap_or(0);
    if count > MOST_POINTS {
        return Err(Broken);
    }
    let taught = usize::from(from.u16()?);
    from.take(taught)?;
    let mut flags = Vec::with_capacity(count);
    while flags.len() < count {
        let flag = from.u8()?;
        let again = if flag & 8 != 0 { from.u8()? } else { 0 };
        for _ in 0..=again {
            flags.push(flag);
        }
    }
    flags.truncate(count);
    let mut along = |near: u8, same: u8| -> Result<Vec<i32>, Broken> {
        let mut now = 0;
        let each = flags.iter().map(|flag| {
            now += match (flag & near != 0, flag & same != 0) {
                (true, up) => i32::from(from.u8()?) * if up { 1 } else { -1 },
                (false, true) => 0,
                (false, false) => i32::from(from.i16()?),
            };
            Ok(now)
        });
        each.collect()
    };
    let (xs, ys) = (along(2, 16)?, along(4, 32)?);
    let points = flags.iter().zip(xs).zip(ys).map(|((flag, x), y)| Point {
        x,
        y,
        on: flag & 1 != 0,
    });
    Ok(Shape::Points {
        points: points.collect(),
        ends,
    })
}

/// Which outline each letter has, from the largest list there is.
fn letters(cmap: Data<'_>, count: usize) -> Result<Vec<(u32, u16)>, Broken> {
    let mut best: Option<(u8, Data<'_>)> = None;
    for n in 0..cmap.at(2)? {
        let entry = 4 + 8 * n;
        let (kind, how) = (cmap.u16(entry)?, cmap.u16(entry + 2)?);
        let table = cmap.from(cmap.far(entry + 4)?)?;
        let good = match (kind, how, table.u16(0)?) {
            (0 | 3, _, 12) => 3,
            (3, 1, 4) | (0, _, 4) => 2,
            (0 | 3, _, 6) => 1,
            _ => 0,
        };
        if good > best.map_or(0, |b| b.0) {
            best = Some((good, table));
        }
    }
    let table = best.ok_or(Broken)?.1;
    let mut out = Vec::new();
    let mut add = |c: u32, glyph: usize| {
        if glyph > 0 && glyph < count && out.len() < 0x11_0000 {
            out.push((c, glyph as u16));
        }
    };
    match table.u16(0)? {
        12 => {
            for n in 0..table.far(12)?.min(100_000) {
                let at = 16 + 12 * n;
                let (from, to, first) = (table.u32(at)?, table.u32(at + 4)?, table.far(at + 8)?);
                if from > to || to > 0x10_ffff {
                    return Err(Broken);
                }
                for c in from..=to.min(from.saturating_add(count as u32)) {
                    add(c, first.saturating_add((c - from) as usize));
                }
            }
        }
        6 => {
            let from = table.u16(6)?;
            for n in 0..table.at(8)? {
                add(u32::from(from) + n as u32, table.at(10 + 2 * n)?);
            }
        }
        _ => {
            let double = table.at(6)?;
            for at in (0..double).step_by(2) {
                let (end, start) = (table.u16(14 + at)?, table.u16(16 + double + at)?);
                let step = table.u16(16 + 2 * double + at)?;
                let place = 16 + 3 * double + at;
                let offset = table.at(place)?;
                for c in start..=end {
                    if c == 0xffff {
                        break;
                    }
                    let glyph = if offset == 0 {
                        c.wrapping_add(step)
                    } else {
                        match table.u16(place + offset + 2 * usize::from(c - start)) {
                            Ok(0) | Err(_) => 0,
                            Ok(own) => own.wrapping_add(step),
                        }
                    };
                    add(u32::from(c), usize::from(glyph));
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup_by_key(|l| l.0);
    Ok(out)
}
