// SPDX-License-Identifier: Apache-2.0
//! What a pen leaves along an outline (SVG 2, 13.5): pieces that lie over each other, all
//! turning the same way, so that together they cover what the stroke does.

use alloc::vec::Vec;

use crate::{Chain, MOST_SPOTS, Spot, sin_cos, sqrt};

/// How a line ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cap {
    #[default]
    Flat,
    Round,
    Square,
}

/// How two lines meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Join {
    #[default]
    Sharp,
    Round,
    Cut,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pen {
    pub wide: f32,
    pub cap: Cap,
    pub join: Join,
    /// How far out a sharp corner may go, in widths of the line.
    pub sharpest: f32,
    /// Lengths that are drawn and left out, by turns, and where in them it begins.
    pub dashes: Vec<f32>,
    pub from: f32,
}

impl Default for Pen {
    fn default() -> Self {
        Pen {
            wide: 1.0,
            cap: Cap::Flat,
            join: Join::Sharp,
            sharpest: 4.0,
            dashes: Vec::new(),
            from: 0.0,
        }
    }
}

struct Out {
    pieces: Vec<Vec<Spot>>,
    /// Half the width of the pen, and how many corners a round end has.
    half: f32,
    round: Vec<Spot>,
}

impl Out {
    /// Takes a piece, turned the way all of them turn.
    fn take(&mut self, mut piece: Vec<Spot>) {
        let next = piece.iter().skip(1).chain(piece.first());
        let area: f32 = piece
            .iter()
            .zip(next)
            .map(|(a, b)| a.0 * b.1 - a.1 * b.0)
            .sum();
        if area < 0.0 {
            piece.reverse();
        }
        self.pieces.push(piece);
    }

    fn dot(&mut self, at: Spot) {
        let all = self.round.iter().map(|r| (at.0 + r.0, at.1 + r.1));
        let piece = all.collect();
        self.take(piece);
    }
}

fn off(a: Spot, b: Spot) -> (Spot, f32) {
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    let long = sqrt(x * x + y * y);
    if long <= 1e-9 {
        return ((0.0, 0.0), 0.0);
    }
    ((x / long, y / long), long)
}

impl Pen {
    /// The pieces a stroke along `lines` is made of. `size` is how much larger they will be
    /// seen: a round end needs no more corners than that shows.
    pub fn along(&self, lines: &[Chain], size: f32) -> Vec<Vec<Spot>> {
        let half = self.wide / 2.0;
        if half <= 0.0 || !half.is_finite() {
            return Vec::new();
        }
        let corners = (sqrt((half * size).max(0.0)) * 20.0) as usize;
        let corners = corners.clamp(16, 200);
        let round = (0..corners).map(|n| {
            let (sin, cos) = sin_cos(n as f32 * 360.0 / corners as f32);
            (cos * half, sin * half)
        });
        let mut out = Out {
            pieces: Vec::new(),
            half,
            round: round.collect(),
        };
        let whole: f32 = self.dashes.iter().sum();
        let broken = whole > 1e-6
            && whole.is_finite()
            && self.dashes.iter().all(|d| *d >= 0.0)
            && whole * size > 0.1;
        for chain in lines {
            if broken {
                for part in self.broken(chain, whole) {
                    self.line(&part, &mut out);
                }
            } else {
                self.line(chain, &mut out);
            }
            if out.pieces.len() > MOST_SPOTS {
                break;
            }
        }
        out.pieces
    }

    /// The parts of a line that are drawn.
    fn broken(&self, (spots, closed): &Chain, whole: f32) -> Vec<Chain> {
        let mut out: Vec<Chain> = Vec::new();
        // An odd count of them goes twice before it begins again.
        let count = self.dashes.len();
        let round = if count % 2 == 1 { 2.0 * whole } else { whole };
        let mut left = self.from % round;
        if left < 0.0 {
            left += round;
        }
        let mut n = 0;
        // A dash of no length at the very start is a dot, and is not passed over.
        while left >= self.dashes[n % count]
            && (self.dashes[n % count] > 0.0 || left > 0.0)
            && n < 2 * count
        {
            left -= self.dashes[n % count];
            n += 1;
        }
        let mut rest = self.dashes[n % count] - left;
        let ends = spots.iter().skip(1).copied();
        let ends = ends.chain(spots.first().copied().filter(|_| *closed));
        let Some(mut at) = spots.first().copied() else {
            return out;
        };
        let mut piece = Vec::from([at]);
        for to in ends {
            let (way, long) = off(at, to);
            let from = at;
            let mut gone = 0.0;
            while long - gone > rest {
                gone += rest;
                at = (from.0 + way.0 * gone, from.1 + way.1 * gone);
                piece.push(at);
                let done = core::mem::replace(&mut piece, Vec::from([at]));
                if n % 2 == 0 {
                    out.push((done, false));
                }
                n += 1;
                rest = self.dashes[n % count];
                if out.len() + n > MOST_SPOTS / 4 {
                    return out;
                }
            }
            rest -= long - gone;
            at = to;
            piece.push(at);
        }
        if n % 2 == 0 {
            out.push((piece, false));
        }
        // Where a closed line begins and ends, the dash that goes over is one.
        let at = spots[0];
        let goes_over = *closed
            && out.len() > 1
            && out[0].0.first() == Some(&at)
            && out.last().is_some_and(|l| l.0.last() == Some(&at));
        if goes_over {
            let first = out.remove(0).0;
            if let Some(last) = out.last_mut() {
                last.0.extend(first.into_iter().skip(1));
            }
        }
        out
    }

    fn line(&self, (spots, closed): &Chain, out: &mut Out) {
        let half = out.half;
        let mut all: Vec<Spot> = Vec::with_capacity(spots.len());
        for s in spots {
            if all.last().is_none_or(|l| off(*l, *s).1 > 0.0) {
                all.push(*s);
            }
        }
        while *closed && all.len() > 1 && off(all[0], all[all.len() - 1]).1 <= 0.0 {
            all.pop();
        }
        if all.len() < 2 {
            // A line of no length is only its two ends.
            if let Some(&(x, y)) = all.first() {
                match self.cap {
                    Cap::Flat => {}
                    Cap::Round => out.dot((x, y)),
                    Cap::Square => out.take(Vec::from([
                        (x - half, y - half),
                        (x + half, y - half),
                        (x + half, y + half),
                        (x - half, y + half),
                    ])),
                }
            }
            return;
        }
        let count = all.len();
        let parts = if *closed { count } else { count - 1 };
        for n in 0..parts {
            let (mut a, mut b) = (all[n], all[(n + 1) % count]);
            let (way, _) = off(a, b);
            if !closed && self.cap == Cap::Square {
                if n == 0 {
                    a = (a.0 - way.0 * half, a.1 - way.1 * half);
                }
                if n + 1 == parts {
                    b = (b.0 + way.0 * half, b.1 + way.1 * half);
                }
            }
            let side = (-way.1 * half, way.0 * half);
            out.take(Vec::from([
                (a.0 + side.0, a.1 + side.1),
                (b.0 + side.0, b.1 + side.1),
                (b.0 - side.0, b.1 - side.1),
                (a.0 - side.0, a.1 - side.1),
            ]));
            if n + 1 < parts || *closed {
                let (next, _) = off(all[(n + 1) % count], all[(n + 2) % count]);
                self.corner(all[(n + 1) % count], way, next, out);
            }
        }
        if !closed && self.cap == Cap::Round {
            out.dot(all[0]);
            out.dot(all[count - 1]);
        }
    }

    /// Fills the gap on the outside of the corner at `at`, between a line that comes along
    /// `one` and one that goes on along `two`.
    fn corner(&self, at: Spot, one: Spot, two: Spot, out: &mut Out) {
        let half = out.half;
        let turn = one.0 * two.1 - one.1 * two.0;
        let along = one.0 * two.0 + one.1 * two.1;
        if turn.abs() < 1e-5 && along > 0.0 {
            return;
        }
        if self.join == Join::Round {
            out.dot(at);
            return;
        }
        // The outside is where it does not turn to.
        let side = if turn > 0.0 { -half } else { half };
        let a = (at.0 - one.1 * side, at.1 + one.0 * side);
        let b = (at.0 - two.1 * side, at.1 + two.0 * side);
        let mut piece = Vec::from([at, a]);
        // The tip lies 1 / sin(θ/2) half widths out: that squared is 2 / (1 + cos).
        let far = 2.0 / (1.0 + along).max(1e-9);
        if self.join == Join::Sharp && far <= self.sharpest * self.sharpest {
            let (x, y) = (a.0 + b.0 - 2.0 * at.0, a.1 + b.1 - 2.0 * at.1);
            // Half the way to both sides, as much longer as the tip is out.
            let more = far / 2.0;
            piece.push((at.0 + x * more, at.1 + y * more));
        }
        piece.push(b);
        out.take(piece);
    }
}
