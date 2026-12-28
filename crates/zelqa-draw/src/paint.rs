// SPDX-License-Identifier: Apache-2.0
//! Outlines become pixels: each is covered by as much as the outline covers of it.

use alloc::vec::Vec;

use crate::{Matrix, Spot, sqrt};

/// Lines looked at down through each pixel. Across, the cover is exact on each.
const LINES: i32 = 16;

/// What counts as inside an outline that crosses itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fill {
    /// All that it goes round.
    #[default]
    Round,
    /// What it goes round an odd number of times.
    Odd,
}

/// A colour (red, green, blue, and how much it covers) at a place from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stop {
    pub at: f32,
    pub ink: [u8; 4],
}

/// What an outline is filled with. `to` leads from the picture's pixels to where the
/// places of the ink are counted.
#[derive(Debug, Clone, PartialEq)]
pub enum Ink {
    Flat([u8; 4]),
    /// Over from one place to another.
    Along {
        from: Spot,
        till: Spot,
        stops: Vec<Stop>,
        to: Matrix,
    },
    /// Out from a middle to a ring, or from another ring to that.
    Out {
        middle: Spot,
        far: f32,
        inner: (Spot, f32),
        stops: Vec<Stop>,
        to: Matrix,
    },
}

/// The colour so far along.
pub fn between(stops: &[Stop], at: f32) -> [u8; 4] {
    let Some(next) = stops.iter().position(|s| s.at > at) else {
        return stops.last().map_or([0; 4], |s| s.ink);
    };
    let Some(before) = next.checked_sub(1) else {
        return stops[0].ink;
    };
    let (a, b) = (stops[before], stops[next]);
    let part = (at - a.at) / (b.at - a.at);
    let mut out = [0; 4];
    for (n, v) in out.iter_mut().enumerate() {
        let (a, b) = (f32::from(a.ink[n]), f32::from(b.ink[n]));
        *v = (a + (b - a) * part + 0.5) as u8;
    }
    out
}

impl Ink {
    /// The colour at a place of the picture.
    pub fn at(&self, x: f32, y: f32) -> [u8; 4] {
        match self {
            Ink::Flat(ink) => *ink,
            Ink::Along {
                from,
                till,
                stops,
                to,
            } => {
                let (x, y) = to.at((x, y));
                let (dx, dy) = (till.0 - from.0, till.1 - from.1);
                let long = dx * dx + dy * dy;
                let at = match long > 0.0 {
                    true => ((x - from.0) * dx + (y - from.1) * dy) / long,
                    false => 1.0,
                };
                between(stops, at)
            }
            Ink::Out {
                middle,
                far,
                inner,
                stops,
                to,
            } => {
                let spot = to.at((x, y));
                match ring(*inner, (*middle, *far), spot) {
                    Some(at) => between(stops, at),
                    None => [0; 4],
                }
            }
        }
    }
}

/// How far from one ring (0) to another (1) the one between them is that goes through a
/// place: the last such. None goes through what the two never reach.
fn ring(((x0, y0), r0): (Spot, f32), ((x1, y1), r1): (Spot, f32), (x, y): Spot) -> Option<f32> {
    let (dx, dy, dr) = (x1 - x0, y1 - y0, r1 - r0);
    let (px, py) = (x - x0, y - y0);
    // |p - t d| = r0 + t dr
    let a = dx * dx + dy * dy - dr * dr;
    let b = px * dx + py * dy + r0 * dr;
    let c = px * px + py * py - r0 * r0;
    let fits = |t: f32| (r0 + t * dr >= 0.0).then_some(t);
    if a.abs() < 1e-6 {
        if b.abs() < 1e-6 {
            return Some(1.0);
        }
        return fits(c / (2.0 * b));
    }
    let under = b * b - a * c;
    if under < 0.0 {
        return None;
    }
    let root = sqrt(under);
    let (one, two) = ((b + root) / a, (b - root) / a);
    fits(one.max(two)).or_else(|| fits(one.min(two)))
}

/// A side of an outline, downwards, and which way it went.
#[derive(Debug, Clone, Copy)]
struct Side {
    top: f32,
    low: f32,
    /// Where it is at the height 0, and how much further right for each pixel down.
    x: f32,
    lean: f32,
    way: i32,
}

/// Goes over all the pixels the outlines `all` cover in a picture of `w` by `h`: gives the
/// place, and the cover from 0 to 1.
pub fn cover(
    all: &[Vec<Spot>],
    how: Fill,
    (w, h): (i32, i32),
    plot: &mut dyn FnMut(i32, i32, f32),
) {
    let mut sides: Vec<Side> = Vec::new();
    for spots in all {
        let next = spots.iter().skip(1).chain(spots.first());
        for (a, b) in spots.iter().zip(next) {
            let (top, low, way) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
            let wanted = low.1 > 0.0 && top.1 < h as f32 && low.1 > top.1;
            if wanted && [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) {
                let lean = (low.0 - top.0) / (low.1 - top.1);
                sides.push(Side {
                    top: top.1,
                    low: low.1,
                    x: top.0 - lean * top.1,
                    lean,
                    way,
                });
            }
        }
    }
    sides.sort_by(|a, b| a.top.total_cmp(&b.top));
    let Some(first) = sides.first() else {
        return;
    };
    let lowest = sides.iter().map(|s| s.low).fold(0.0, f32::max);
    let rows = (first.top.max(0.0) as i32)..((lowest as i32 + 1).min(h));
    let mut upcoming = sides.iter().peekable();
    let mut here: Vec<Side> = Vec::new();
    let mut crossed: Vec<(f32, i32)> = Vec::new();
    let edge = w as f32;
    // How much is covered of each pixel by itself, and where a stretch of whole ones
    // begins (1) and ends (-1).
    let mut parts = alloc::vec![0.0f32; w as usize + 1];
    let mut whole = alloc::vec![0i32; w as usize + 1];
    for y in rows {
        let (mut left, mut right) = (w, 0);
        for n in 0..LINES {
            let at = y as f32 + (n as f32 + 0.5) / LINES as f32;
            while let Some(side) = upcoming.next_if(|s| s.top <= at) {
                here.push(*side);
            }
            here.retain(|s| s.low > at);
            crossed.clear();
            crossed.extend(here.iter().map(|s| (s.x + s.lean * at, s.way)));
            crossed.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut turns = 0;
            let mut from = 0.0;
            for &(x, way) in &crossed {
                let was = turns;
                turns += way;
                let inside = |turns: i32| match how {
                    Fill::Round => turns != 0,
                    Fill::Odd => turns % 2 != 0,
                };
                match (inside(was), inside(turns)) {
                    (false, true) => from = x,
                    (true, false) => {
                        let (a, b) = (from.clamp(0.0, edge), x.clamp(0.0, edge));
                        if b <= a {
                            continue;
                        }
                        let (i, j) = (a as i32, b as i32);
                        (left, right) = (left.min(i), right.max((j + 1).min(w)));
                        if i == j {
                            parts[i as usize] += b - a;
                        } else {
                            parts[i as usize] += (i + 1) as f32 - a;
                            parts[j as usize] += b - j as f32;
                            whole[i as usize + 1] += 1;
                            whole[j as usize] -= 1;
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut open = 0;
        for x in left..right {
            let at = x as usize;
            open += whole[at];
            let all = (open as f32 + parts[at]) / LINES as f32;
            if all > 0.0 {
                plot(x, y, all.min(1.0));
            }
        }
        if left < right {
            parts[left as usize..=right as usize].fill(0.0);
            whole[left as usize..=right as usize].fill(0);
        }
    }
}

/// A picture to draw on: its pixels hold how much they cover, red, green and blue, from the
/// highest byte down, the colours multiplied by the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

/// `ink`, covering `part` of 255 parts of itself, over `under`.
fn over(under: u32, ink: [u8; 4], part: f32) -> u32 {
    let a = (f32::from(ink[3]) * part + 0.5) as u32;
    let times = |v: u32, by: u32| (v * by + 127) / 255;
    let mut out = (a + times(under >> 24, 255 - a)) << 24;
    for (n, v) in ink[..3].iter().enumerate() {
        let shift = 16 - 8 * n;
        let own = times(u32::from(*v), a) + times(under >> shift & 255, 255 - a);
        out |= own.min(255) << shift;
    }
    out
}

impl Sheet {
    /// An empty one. Sizes are kept to what a page could want.
    pub fn new(w: i32, h: i32) -> Self {
        let (w, h) = (w.clamp(1, 8192), h.clamp(1, 8192));
        Sheet {
            w,
            h,
            px: alloc::vec![0; w as usize * h as usize],
        }
    }

    /// Fills the outlines, `part` of the ink's own cover, and only where `within` lets it.
    pub fn fill(
        &mut self,
        all: &[Vec<Spot>],
        how: Fill,
        ink: &Ink,
        part: f32,
        within: Option<&[u8]>,
    ) {
        let (w, px) = (self.w as usize, &mut self.px);
        cover(all, how, (self.w, self.h), &mut |x, y, much| {
            let at = y as usize * w + x as usize;
            let lets = within.map_or(1.0, |m| f32::from(m[at]) / 255.0);
            let own = ink.at(x as f32 + 0.5, y as f32 + 0.5);
            px[at] = over(px[at], own, much * lets * part);
        });
    }

    /// How much of each pixel the outlines cover, of 255, and of that no more than `within`.
    pub fn mask(&self, all: &[Vec<Spot>], how: Fill, within: Option<&[u8]>) -> Vec<u8> {
        let mut out = alloc::vec![0u8; self.px.len()];
        cover(all, how, (self.w, self.h), &mut |x, y, much| {
            let at = y as usize * self.w as usize + x as usize;
            let lets = within.map_or(255.0, |m| f32::from(m[at]));
            out[at] = (much * lets + 0.5) as u8;
        });
        out
    }

    /// Lays another of the same size over this, `part` of it.
    pub fn lay(&mut self, other: &Sheet, part: f32) {
        let part = (part.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        for (under, own) in self.px.iter_mut().zip(&other.px) {
            let times = |v: u32, by: u32| (v * by + 127) / 255;
            let a = times(own >> 24, part);
            let mut out = 0;
            for shift in [24, 16, 8, 0] {
                let v = times(own >> shift & 255, part) + times(*under >> shift & 255, 255 - a);
                out |= v.min(255) << shift;
            }
            *under = out;
        }
    }
}
