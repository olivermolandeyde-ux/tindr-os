// SPDX-License-Identifier: Apache-2.0
//! Weights that glide: how far each point of an outline is from where it stands in the
//! weight the font is drawn in.

use alloc::vec;
use alloc::vec::Vec;

use crate::font::Point;
use crate::pairs::share;
use crate::{Broken, Data, Stream};

/// One way a font glides: its name, and its least, own and greatest value.
#[derive(Debug)]
struct Axis {
    tag: [u8; 4],
    values: (f32, f32, f32),
    /// Where the font says those in between are.
    bends: Vec<(f32, f32)>,
}

/// How a font is to be cut: how heavy, and what is said of other axes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Cut {
    pub weight: u16,
    /// By their names, in thousandths. The last that is said of one counts.
    pub others: Vec<([u8; 4], i32)>,
}

impl From<u16> for Cut {
    fn from(weight: u16) -> Self {
        Cut {
            weight,
            others: Vec::new(),
        }
    }
}

impl Cut {
    /// What is said of an axis.
    pub fn of(&self, tag: [u8; 4]) -> Option<f32> {
        let said = self.others.iter().rev().find(|o| o.0 == tag);
        match said {
            Some(said) => Some(said.1 as f32 / 1000.0),
            None => (tag == *b"wght").then_some(f32::from(self.weight)),
        }
    }
}

#[derive(Debug)]
pub struct Glide {
    axes: Vec<Axis>,
    steps: Vec<u8>,
}

impl Glide {
    pub fn read(fvar: &[u8], avar: Option<&[u8]>, gvar: Option<&[u8]>) -> Option<Self> {
        let fvar = Data(fvar);
        let from = fvar.at(4).ok()?;
        let count = fvar.at(8).ok()?;
        let size = fvar.at(10).ok()?;
        let steps = gvar?.to_vec();
        let mut axes = Vec::new();
        for n in 0..count.min(64) {
            let at = from + n * size;
            let value = |at: usize| Some(fvar.u32(at).ok()? as i32 as f32 / 65536.0);
            let values = (value(at + 4)?, value(at + 8)?, value(at + 12)?);
            if !(values.0 <= values.1 && values.1 <= values.2) {
                return None;
            }
            axes.push(Axis {
                tag: fvar.part(at, 4).ok()?.try_into().ok()?,
                values,
                bends: avar.and_then(|a| bends(a, n).ok()).unwrap_or_default(),
            });
        }
        (!axes.is_empty() && axes.len() == count).then_some(Glide { axes, steps })
    }

    /// The least, own and greatest value of an axis, if it has that.
    pub fn ends(&self, tag: [u8; 4]) -> Option<(f32, f32, f32)> {
        let axis = self.axes.iter().find(|a| a.tag == tag)?;
        Some(axis.values)
    }

    /// Where a cut is on each axis: from -1 for the least over 0 to 1 for the greatest.
    pub fn places(&self, cut: &Cut) -> Vec<f32> {
        let each = self
            .axes
            .iter()
            .map(|a| cut.of(a.tag).map_or(0.0, |v| a.place(v)));
        each.collect()
    }

    /// How far each of `count` points, and the four that say how wide it is, go at these
    /// `places`. `points` and `ends` are those of an outline, to share out what is not said.
    pub fn steps(
        &self,
        glyph: u16,
        places: &[f32],
        count: usize,
        points: &[Point],
        ends: &[usize],
    ) -> Option<Vec<(f32, f32)>> {
        if places.iter().all(|at| *at == 0.0) {
            return None;
        }
        self.sum(glyph, places, count, points, ends).ok()
    }

    fn sum(
        &self,
        glyph: u16,
        places: &[f32],
        count: usize,
        points: &[Point],
        ends: &[usize],
    ) -> Result<Vec<(f32, f32)>, Broken> {
        let data = Data(&self.steps);
        let mut out = vec![(0.0, 0.0); count + 4];
        if data.at(4)? != self.axes.len()
            || places.len() != self.axes.len()
            || usize::from(glyph) >= data.at(12)?
        {
            return Err(Broken);
        }
        let place = |n: usize| {
            if data.u16(14)? & 1 != 0 {
                data.far(20 + 4 * n)
            } else {
                data.at(20 + 2 * n).map(|v| 2 * v)
            }
        };
        let (from, to) = (place(usize::from(glyph))?, place(usize::from(glyph) + 1)?);
        let size = to.checked_sub(from).ok_or(Broken)?;
        if size == 0 {
            return Ok(out);
        }
        let own = data.part(data.far(16)?.checked_add(from).ok_or(Broken)?, size)?;
        let mut head = Stream::new(own);
        let kinds = head.u16()?;
        let mut numbers = Stream::new(own);
        numbers.at = usize::from(head.u16()?);
        let shared = if kinds & 0x8000 != 0 {
            named(&mut numbers)?
        } else {
            None
        };
        let peaks = data.far(8)?;
        for _ in 0..kinds & 0xfff {
            let size = usize::from(head.u16()?);
            let kind = head.u16()?;
            let one = |d: Data<'_>, at: usize| d.i16(at).map(|v| f32::from(v) / 16384.0);
            let row = 2 * self.axes.len();
            let peak = match kind & 0x8000 {
                0 => data.from(peaks + usize::from(kind & 0xfff) * row)?,
                _ => Data(head.take(row)?),
            };
            let between = match kind & 0x4000 {
                0 => None,
                _ => Some((Data(head.take(row)?), Data(head.take(row)?))),
            };
            let mut much = 1.0;
            for (n, &at) in places.iter().enumerate() {
                let peak = one(peak, 2 * n)?;
                let (low, high) = match between {
                    Some((low, high)) => (one(low, 2 * n)?, one(high, 2 * n)?),
                    None => (peak.min(0.0), peak.max(0.0)),
                };
                much *= share(at, low, peak, high);
            }
            let mut own = Stream::new(numbers.take(size)?);
            if much == 0.0 {
                continue;
            }
            let private;
            let which = if kind & 0x2000 != 0 {
                private = named(&mut own)?;
                &private
            } else {
                &shared
            };
            let told = which.as_ref().map_or(count + 4, Vec::len);
            let xs = deltas(&mut own, told)?;
            let ys = deltas(&mut own, told)?;
            let Some(which) = which else {
                for (n, step) in out.iter_mut().enumerate() {
                    step.0 += much * xs[n];
                    step.1 += much * ys[n];
                }
                continue;
            };
            let mut steps: Vec<Option<(f32, f32)>> = vec![None; count + 4];
            for (n, &point) in which.iter().enumerate() {
                if let Some(step) = steps.get_mut(point) {
                    *step = Some((xs[n], ys[n]));
                }
            }
            share_out(&mut steps, points, ends);
            for (all, own) in out.iter_mut().zip(steps) {
                let own = own.unwrap_or((0.0, 0.0));
                all.0 += much * own.0;
                all.1 += much * own.1;
            }
        }
        Ok(out)
    }
}

impl Axis {
    fn place(&self, value: f32) -> f32 {
        let (low, own, high) = self.values;
        let v = value.clamp(low, high);
        let at = if v < own {
            (v - own) / (own - low)
        } else if v > own {
            (v - own) / (high - own)
        } else {
            0.0
        };
        let after = self.bends.iter().position(|b| b.0 >= at);
        match after {
            Some(n) if n > 0 => {
                let (a, b) = (self.bends[n - 1], self.bends[n]);
                if b.0 > a.0 {
                    a.1 + (b.1 - a.1) * (at - a.0) / (b.0 - a.0)
                } else {
                    b.1
                }
            }
            _ => at,
        }
    }
}

/// The pairs of `avar` for one axis: where it is, and where it is to count as.
fn bends(avar: &[u8], which: usize) -> Result<Vec<(f32, f32)>, Broken> {
    let mut from = Stream::new(avar);
    from.take(8)?;
    let mut out = Vec::new();
    for n in 0..=which {
        for _ in 0..from.u16()? {
            let pair = (from.i16()?, from.i16()?);
            if n == which {
                out.push((f32::from(pair.0) / 16384.0, f32::from(pair.1) / 16384.0));
            }
        }
    }
    Ok(out)
}

/// The points that are told of; `None` is all of them.
fn named(from: &mut Stream<'_>) -> Result<Option<Vec<usize>>, Broken> {
    let first = usize::from(from.u8()?);
    let count = match first {
        0 => return Ok(None),
        n if n < 128 => n,
        n => (n & 127) << 8 | usize::from(from.u8()?),
    };
    let mut out = Vec::with_capacity(count);
    let mut now = 0;
    while out.len() < count {
        let run = from.u8()?;
        for _ in 0..=run & 127 {
            now += if run & 128 != 0 {
                usize::from(from.u16()?)
            } else {
                usize::from(from.u8()?)
            };
            out.push(now);
        }
    }
    out.truncate(count);
    Ok(Some(out))
}

fn deltas(from: &mut Stream<'_>, count: usize) -> Result<Vec<f32>, Broken> {
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let run = from.u8()?;
        for _ in 0..=run & 63 {
            out.push(match run & 0xc0 {
                0x80 | 0xc0 => 0.0,
                0x40 => f32::from(from.i16()?),
                _ => f32::from(from.u8()? as i8),
            });
        }
    }
    out.truncate(count);
    Ok(out)
}

/// The points of a contour that nothing is said of go along with those beside them.
fn share_out(steps: &mut [Option<(f32, f32)>], points: &[Point], ends: &[usize]) {
    let mut from = 0;
    for &end in ends {
        let end = end.min(points.len());
        let told: Vec<usize> = (from..end).filter(|&n| steps[n].is_some()).collect();
        for (n, &a) in told.iter().enumerate() {
            let b = told[(n + 1) % told.len()];
            let mut at = if a + 1 == end { from } else { a + 1 };
            let (Some(first), Some(second)) = (steps[a], steps[b]) else {
                continue;
            };
            while at != b {
                let along = |p: i32, pa: i32, pb: i32, da: f32, db: f32| {
                    let (low, high, dl, dh) = if pa <= pb {
                        (pa, pb, da, db)
                    } else {
                        (pb, pa, db, da)
                    };
                    if low == high {
                        if da == db { da } else { 0.0 }
                    } else if p <= low {
                        dl
                    } else if p >= high {
                        dh
                    } else {
                        dl + (dh - dl) * (p - low) as f32 / (high - low) as f32
                    }
                };
                let (p, pa, pb) = (points[at], points[a], points[b]);
                steps[at] = Some((
                    along(p.x, pa.x, pb.x, first.0, second.0),
                    along(p.y, pa.y, pb.y, first.1, second.1),
                ));
                at = if at + 1 == end { from } else { at + 1 };
            }
        }
        from = end;
    }
}
