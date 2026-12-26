// SPDX-License-Identifier: Apache-2.0
//! Outlines that are small programs: the kind of OpenType fonts with `CFF`.

use alloc::vec::Vec;
use core::ops::Range;

use crate::font::{Contour, PARTS, pieces};
use crate::{Broken, Data, Stream};

/// The most steps one outline may take, and how deep one part may call another.
const MOST_STEPS: u32 = 100_000;
const DEEPEST: u8 = 10;

#[derive(Debug)]
pub struct Strings {
    data: Vec<u8>,
    glyphs: Vec<Range<usize>>,
    /// The parts that all outlines share.
    shared: Vec<Range<usize>>,
    /// The parts of each group of outlines, and which group each outline is in.
    own: Vec<Vec<Range<usize>>>,
    groups: Vec<u8>,
}

/// A list of stretches of bytes, and where it ends.
fn list(data: Data<'_>, at: usize) -> Result<(Vec<Range<usize>>, usize), Broken> {
    let count = data.at(at)?;
    if count == 0 {
        return Ok((Vec::new(), at + 2));
    }
    let wide = usize::from(data.u8(at + 2)?);
    if !(1..=4).contains(&wide) {
        return Err(Broken);
    }
    let base = at + 2 + (count + 1) * wide;
    let place = |n: usize| -> Result<usize, Broken> {
        let bytes = data.part(at + 3 + n * wide, wide)?;
        let v = bytes.iter().fold(0usize, |v, b| v << 8 | usize::from(*b));
        Ok(base + v)
    };
    let mut out = Vec::with_capacity(count);
    let mut from = place(0)?;
    for n in 1..=count {
        let to = place(n)?;
        if to < from || to > data.0.len() {
            return Err(Broken);
        }
        out.push(from..to);
        from = to;
    }
    Ok((out, from))
}

/// The numbers that `key` says in a list of keys.
fn said(data: &[u8], key: u16) -> Result<Option<Vec<i32>>, Broken> {
    let mut from = Stream::new(data);
    let mut held = Vec::new();
    while from.at < data.len() {
        let first = from.u8()?;
        match first {
            0..=21 => {
                let own = match first {
                    12 => 0x0c00 | u16::from(from.u8()?),
                    n => u16::from(n),
                };
                if own == key {
                    return Ok(Some(held));
                }
                held.clear();
            }
            29 => held.push(from.u32()? as i32),
            30 => {
                // A number with a fraction: none that is used here is one.
                while from.u8()? & 15 != 15 {}
                held.push(0);
            }
            _ => held.push(number(first, &mut from)?),
        }
    }
    Ok(None)
}

fn number(first: u8, from: &mut Stream<'_>) -> Result<i32, Broken> {
    let own = i32::from(first);
    Ok(match first {
        28 => i32::from(from.i16()?),
        32..=246 => own - 139,
        247..=250 => (own - 247) * 256 + i32::from(from.u8()?) + 108,
        251..=254 => -(own - 251) * 256 - i32::from(from.u8()?) - 108,
        _ => return Err(Broken),
    })
}

impl Strings {
    pub fn read(table: &[u8]) -> Result<Self, Broken> {
        let data = Data(table);
        if data.u8(0)? != 1 {
            return Err(Broken);
        }
        let (_, at) = list(data, usize::from(data.u8(2)?))?;
        let (tops, at) = list(data, at)?;
        let (_, at) = list(data, at)?;
        let (shared, _) = list(data, at)?;
        let top = &table[tops.first().ok_or(Broken)?.clone()];
        let place = |dict: &[u8], key: u16| -> Result<Option<usize>, Broken> {
            let v = said(dict, key)?.and_then(|v| v.first().copied());
            v.map(|v| usize::try_from(v).map_err(|_| Broken))
                .transpose()
        };
        let (glyphs, _) = list(data, place(top, 17)?.ok_or(Broken)?)?;
        let parts = |dict: &[u8]| -> Result<Vec<Range<usize>>, Broken> {
            let Some([size, at]) = said(dict, 18)?
                .as_deref()
                .and_then(|v| v.first_chunk::<2>().copied())
            else {
                return Ok(Vec::new());
            };
            let (size, at) = (size.max(0) as usize, at.max(0) as usize);
            match place(data.part(at, size)?, 19)? {
                Some(from) => Ok(list(data, at + from)?.0),
                None => Ok(Vec::new()),
            }
        };
        let mut own = Vec::new();
        let mut groups = Vec::new();
        match (place(top, 0x0c24)?, place(top, 0x0c25)?) {
            (Some(dicts), Some(select)) => {
                for dict in list(data, dicts)?.0 {
                    own.push(parts(&table[dict])?);
                }
                groups = select_groups(data.from(select)?, glyphs.len())?;
            }
            _ => own.push(parts(top)?),
        }
        Ok(Strings {
            data: table.to_vec(),
            glyphs,
            shared,
            own,
            groups,
        })
    }

    pub fn draw(&self, glyph: u16, out: &mut Vec<Contour>) {
        let at = usize::from(glyph);
        let Some(string) = self.glyphs.get(at) else {
            return;
        };
        let group = self.groups.get(at).copied().unwrap_or(0);
        let mut pen = Pen {
            strings: self,
            own: self.own.get(usize::from(group)).map_or(&[], |o| &o[..]),
            stack: Vec::new(),
            at: (0.0, 0.0),
            hints: 0,
            begun: false,
            steps: 0,
            line: Vec::new(),
            out,
        };
        // What was drawn before something went wrong is still shown.
        let _ = pen.run(string.clone(), 0);
        pen.close();
    }
}

fn select_groups(data: Data<'_>, count: usize) -> Result<Vec<u8>, Broken> {
    if data.u8(0)? == 0 {
        return data.part(1, count).map(<[u8]>::to_vec);
    }
    let mut out = Vec::with_capacity(count);
    for n in 0..data.at(1)? {
        let group = data.u8(5 + 3 * n)?;
        let to = data.at(6 + 3 * n)?.min(count);
        if to > out.len() {
            out.resize(to, group);
        }
    }
    Ok(out)
}

struct Pen<'a> {
    strings: &'a Strings,
    own: &'a [Range<usize>],
    stack: Vec<f32>,
    at: (f32, f32),
    hints: usize,
    /// The width, which may stand before the first step, is gone past.
    begun: bool,
    steps: u32,
    line: Contour,
    out: &'a mut Vec<Contour>,
}

impl Pen<'_> {
    fn close(&mut self) {
        let line = core::mem::take(&mut self.line);
        if line.len() > 2 {
            self.out.push(line);
        }
    }

    fn put(&mut self) {
        let one = |v: f32| (v * PARTS).clamp(-1e8, 1e8) as i32;
        self.line.push((one(self.at.0), one(self.at.1)));
    }

    fn go(&mut self, dx: f32, dy: f32) {
        self.at = (self.at.0 + dx, self.at.1 + dy);
        self.put();
    }

    /// A bend: from here by the first two steps towards, and by the third to its end.
    fn bend(&mut self, by: [f32; 6]) {
        let p = self.at;
        let a = (p.0 + by[0], p.1 + by[1]);
        let b = (a.0 + by[2], a.1 + by[3]);
        let to = (b.0 + by[4], b.1 + by[5]);
        let size = |v: f32| if v < 0.0 { -v } else { v };
        let off =
            |p: f32, q: f32, r: f32, s: f32| size(p - 2.0 * q + r).max(size(q - 2.0 * r + s)) * 3.0;
        let count = pieces((off(p.0, a.0, b.0, to.0), off(p.1, a.1, b.1, to.1)));
        for n in 1..=count {
            let t = n as f32 / count as f32;
            let u = 1.0 - t;
            let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.at = (
                k0 * p.0 + k1 * a.0 + k2 * b.0 + k3 * to.0,
                k0 * p.1 + k1 * a.1 + k2 * b.1 + k3 * to.1,
            );
            self.put();
        }
        self.at = to;
    }

    /// The numbers held, without the width when there is one more than `odd` allows.
    fn first(&mut self, width: bool) {
        if !core::mem::replace(&mut self.begun, true) && width && !self.stack.is_empty() {
            self.stack.remove(0);
        }
    }

    fn call(&mut self, local: bool, depth: u8) -> Result<bool, Broken> {
        let list = if local {
            self.own
        } else {
            &self.strings.shared
        };
        let bias = match list.len() {
            0..=1239 => 107,
            1240..=33_899 => 1131,
            _ => 32_768,
        };
        let at = self.stack.pop().ok_or(Broken)? as i32 + bias;
        let part = usize::try_from(at)
            .ok()
            .and_then(|at| list.get(at))
            .ok_or(Broken)?;
        self.run(part.clone(), depth + 1)
    }

    /// Follows one string. Gives whether the outline has ended.
    fn run(&mut self, string: Range<usize>, depth: u8) -> Result<bool, Broken> {
        if depth > DEEPEST {
            return Err(Broken);
        }
        let strings = self.strings;
        let mut from = Stream::new(&strings.data[string]);
        while from.at < from.data.0.len() {
            self.steps += 1;
            if self.steps > MOST_STEPS || self.stack.len() > 512 {
                return Err(Broken);
            }
            let op = from.u8()?;
            match op {
                255 => {
                    let v = from.u32()? as i32;
                    self.stack.push(v as f32 / 65536.0);
                    continue;
                }
                28 | 32.. => {
                    let v = number(op, &mut from)?;
                    self.stack.push(v as f32);
                    continue;
                }
                10 | 29 => {
                    if self.call(op == 10, depth)? {
                        return Ok(true);
                    }
                    continue;
                }
                11 => return Ok(false),
                _ => {}
            }
            let odd = self.stack.len() % 2 == 1;
            match op {
                1 | 3 | 18 | 23 | 19 | 20 => {
                    self.first(odd);
                    self.hints += self.stack.len() / 2;
                    if matches!(op, 19 | 20) {
                        from.take(self.hints.div_ceil(8))?;
                    }
                }
                14 => return Ok(true),
                4 | 21 | 22 => {
                    let need = if op == 21 { 2 } else { 1 };
                    self.first(self.stack.len() > need);
                    let v = self.stack.last_chunk::<1>().ok_or(Broken)?[0];
                    let (dx, dy) = match op {
                        4 => (0.0, v),
                        22 => (v, 0.0),
                        _ => {
                            let [x, y] = *self.stack.last_chunk::<2>().ok_or(Broken)?;
                            (x, y)
                        }
                    };
                    self.close();
                    self.go(dx, dy);
                }
                _ => {
                    let held = core::mem::take(&mut self.stack);
                    self.lines(op, &held, &mut from)?;
                }
            }
            self.stack.clear();
        }
        Ok(false)
    }

    fn lines(&mut self, op: u8, held: &[f32], from: &mut Stream<'_>) -> Result<(), Broken> {
        let bends = |pen: &mut Self, held: &[f32]| {
            for c in held.as_chunks::<6>().0 {
                pen.bend(*c);
            }
        };
        let straight = |pen: &mut Self, held: &[f32]| {
            for c in held.as_chunks::<2>().0 {
                pen.go(c[0], c[1]);
            }
        };
        match op {
            5 => straight(self, held),
            6 | 7 => {
                for (n, &v) in held.iter().enumerate() {
                    if (n % 2 == 0) == (op == 6) {
                        self.go(v, 0.0);
                    } else {
                        self.go(0.0, v);
                    }
                }
            }
            8 => bends(self, held),
            24 | 25 => {
                let last = if op == 24 { 2 } else { 6 };
                let at = held.len().checked_sub(last).ok_or(Broken)?;
                if op == 24 {
                    bends(self, &held[..at]);
                    straight(self, &held[at..]);
                } else {
                    straight(self, &held[..at]);
                    bends(self, &held[at..]);
                }
            }
            26 | 27 => {
                let (mut more, rest) = match held.len() % 4 {
                    1 => (held[0], &held[1..]),
                    _ => (0.0, held),
                };
                for c in rest.as_chunks::<4>().0 {
                    let more = core::mem::take(&mut more);
                    self.bend(match op {
                        26 => [more, c[0], c[1], c[2], 0.0, c[3]],
                        _ => [c[0], more, c[1], c[2], c[3], 0.0],
                    });
                }
            }
            30 | 31 => {
                let count = held.len() / 4;
                let mut across = op == 31;
                for (n, c) in held.as_chunks::<4>().0.iter().enumerate() {
                    let last = match n + 1 == count && held.len() % 4 == 1 {
                        true => held[held.len() - 1],
                        false => 0.0,
                    };
                    self.bend(match across {
                        true => [c[0], 0.0, c[1], c[2], last, c[3]],
                        false => [0.0, c[0], c[1], c[2], c[3], last],
                    });
                    across = !across;
                }
            }
            12 => {
                let kind = from.u8()?;
                let v = |n: usize| held.get(n).copied().unwrap_or(0.0);
                match kind {
                    34 => {
                        self.bend([v(0), 0.0, v(1), v(2), v(3), 0.0]);
                        self.bend([v(4), 0.0, v(5), -v(2), v(6), 0.0]);
                    }
                    35 => bends(self, held.get(..12).ok_or(Broken)?),
                    36 => {
                        self.bend([v(0), v(1), v(2), v(3), v(4), 0.0]);
                        self.bend([v(5), 0.0, v(6), v(7), v(8), -(v(1) + v(3) + v(7))]);
                    }
                    37 => {
                        let sum = |odd: usize| (0..5).map(|n| v(2 * n + odd)).sum::<f32>();
                        let (dx, dy) = (sum(0), sum(1));
                        let size = |v: f32| if v < 0.0 { -v } else { v };
                        let end = match size(dx) > size(dy) {
                            true => (v(10), -dy),
                            false => (-dx, v(10)),
                        };
                        self.bend([v(0), v(1), v(2), v(3), v(4), v(5)]);
                        self.bend([v(6), v(7), v(8), v(9), end.0, end.1]);
                    }
                    _ => return Err(Broken),
                }
            }
            _ => return Err(Broken),
        }
        Ok(())
    }
}
