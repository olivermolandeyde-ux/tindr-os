// SPDX-License-Identifier: Apache-2.0
//! Outlines: how they are written (SVG 2, 9.3), moved, and made into straight lines.

use alloc::vec::Vec;

use crate::{Chain, MOST_SPOTS, Spot};

/// The square root, by halving the exponent and three steps of Newton's method.
pub fn sqrt(v: f32) -> f32 {
    if v <= 0.0 || !v.is_finite() {
        return 0.0;
    }
    let mut x = f32::from_bits((v.to_bits() >> 1) + 0x1fbd_1df5);
    for _ in 0..3 {
        x = 0.5 * (x + v / x);
    }
    x
}

/// The sine and cosine of an angle in degrees.
pub fn sin_cos(degrees: f32) -> (f32, f32) {
    if !degrees.is_finite() {
        return (0.0, 1.0);
    }
    let turns = degrees % 360.0;
    let turns = if turns < 0.0 { turns + 360.0 } else { turns };
    let quarter = (turns / 90.0) as i32;
    let x = (turns - quarter as f32 * 90.0) * core::f32::consts::PI / 180.0;
    let y = x * x;
    let sin = x * (1.0 - y / 6.0 * (1.0 - y / 20.0 * (1.0 - y / 42.0 * (1.0 - y / 72.0))));
    let cos =
        1.0 - y / 2.0 * (1.0 - y / 12.0 * (1.0 - y / 30.0 * (1.0 - y / 56.0 * (1.0 - y / 90.0))));
    match quarter {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    }
}

/// How places are moved: `x' = ax + cy + e`, `y' = bx + dy + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix(pub [f32; 6]);

impl Default for Matrix {
    fn default() -> Self {
        Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
    }
}

impl Matrix {
    pub const fn moved(x: f32, y: f32) -> Self {
        Matrix([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub const fn scaled(x: f32, y: f32) -> Self {
        Matrix([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    pub fn turned(degrees: f32) -> Self {
        let (sin, cos) = sin_cos(degrees);
        Matrix([cos, sin, -sin, cos, 0.0, 0.0])
    }

    /// First `inner`, then this.
    pub fn of(self, inner: Matrix) -> Self {
        let ([a, b, c, d, e, f], [g, h, i, j, k, l]) = (self.0, inner.0);
        Matrix([
            a * g + c * h,
            b * g + d * h,
            a * i + c * j,
            b * i + d * j,
            a * k + c * l + e,
            b * k + d * l + f,
        ])
    }

    pub fn at(self, (x, y): Spot) -> Spot {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// How much larger it makes things, taken both ways together.
    pub fn size(self) -> f32 {
        let [a, b, c, d, ..] = self.0;
        sqrt((a * d - b * c).abs())
    }

    /// What undoes it, if anything can.
    pub fn undone(self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let all = a * d - b * c;
        if all == 0.0 || !all.is_finite() {
            return None;
        }
        Some(Matrix([
            d / all,
            -b / all,
            -c / all,
            a / all,
            (c * f - d * e) / all,
            (b * e - a * f) / all,
        ]))
    }

    /// Reads `translate(…) rotate(…)` and the others.
    pub fn read(text: &str) -> Option<Self> {
        let mut whole = Matrix::default();
        let mut rest = text.trim();
        while !rest.is_empty() {
            let (name, more) = rest.split_once('(')?;
            let (inner, after) = more.split_once(')')?;
            let mut n = Numbers(inner.as_bytes());
            let mut v = [0.0; 6];
            let mut count = 0;
            while count < 6
                && let Some(one) = n.next()
            {
                v[count] = one;
                count += 1;
            }
            let slant = |degrees: f32| {
                let (sin, cos) = sin_cos(degrees);
                if cos == 0.0 { 0.0 } else { sin / cos }
            };
            let own = match (name.trim(), count) {
                ("matrix", 6) => Matrix(v),
                ("translate", 1 | 2) => Matrix::moved(v[0], v[1]),
                ("scale", 1) => Matrix::scaled(v[0], v[0]),
                ("scale", 2) => Matrix::scaled(v[0], v[1]),
                ("rotate", 1) => Matrix::turned(v[0]),
                ("rotate", 3) => Matrix::moved(v[1], v[2])
                    .of(Matrix::turned(v[0]))
                    .of(Matrix::moved(-v[1], -v[2])),
                ("skewX", 1) => Matrix([1.0, 0.0, slant(v[0]), 1.0, 0.0, 0.0]),
                ("skewY", 1) => Matrix([1.0, slant(v[0]), 0.0, 1.0, 0.0, 0.0]),
                _ => return None,
            };
            whole = whole.of(own);
            rest = after.trim_start_matches([' ', ',', '\n', '\t', '\r']);
        }
        whole.0.iter().all(|v| v.is_finite()).then_some(whole)
    }
}

/// One step of an outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Move(Spot),
    Line(Spot),
    Curve(Spot, Spot, Spot),
    Close,
}

/// An outline as it is written: steps, before they are made straight.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outline(pub Vec<Step>);

/// The numbers in a text, however they stand: `1-2.5.5` is three.
struct Numbers<'a>(&'a [u8]);

impl Numbers<'_> {
    fn skip(&mut self) {
        while let [b' ' | b',' | b'\n' | b'\t' | b'\r', rest @ ..] = self.0 {
            self.0 = rest;
        }
    }

    fn next(&mut self) -> Option<f32> {
        self.skip();
        let mut end = usize::from(matches!(self.0.first(), Some(b'+' | b'-')));
        let (mut point, mut digits) = (false, false);
        while let Some(c) = self.0.get(end) {
            match c {
                b'0'..=b'9' => digits = true,
                b'.' if !point => point = true,
                _ => break,
            }
            end += 1;
        }
        if !digits {
            return None;
        }
        if matches!(self.0.get(end), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(self.0.get(end + 1), Some(b'+' | b'-')));
            let count = self.0[end + 1 + sign..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            if count > 0 {
                end += 1 + sign + count;
            }
        }
        let (own, rest) = self.0.split_at(end);
        self.0 = rest;
        let v: f32 = core::str::from_utf8(own).ok()?.parse().ok()?;
        v.is_finite().then(|| v.clamp(-1e9, 1e9))
    }

    /// One that is written as a single 0 or 1, with nothing needed after it.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        match first {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }

    fn spot(&mut self, from: Spot) -> Option<Spot> {
        Some((self.next()? + from.0, self.next()? + from.1))
    }
}

impl Outline {
    /// Reads the `d` of a path. What stands before a fault is drawn, as the standard asks.
    pub fn read(d: &str) -> Self {
        let mut out = Outline::default();
        out.take(d);
        out
    }

    fn take(&mut self, d: &str) -> Option<()> {
        let mut n = Numbers(d.as_bytes());
        let (mut at, mut start): (Spot, Spot) = ((0.0, 0.0), (0.0, 0.0));
        // The last bend, that a smooth curve goes on from, and what kind it was of.
        let (mut bend, mut kind) = (at, 0u8);
        let mut order = 0u8;
        loop {
            n.skip();
            let first = *n.0.first()?;
            if first.is_ascii_alphabetic() {
                order = first;
                n.0 = &n.0[1..];
            } else if order == 0 || matches!(order, b'z' | b'Z') {
                return None;
            }
            if self.0.is_empty() && !matches!(order, b'm' | b'M') {
                return None;
            }
            if self.0.len() >= MOST_SPOTS {
                return None;
            }
            // After a closed line the next goes on from where that began.
            if matches!(self.0.last(), Some(Step::Close))
                && !matches!(order, b'm' | b'M' | b'z' | b'Z')
            {
                self.0.push(Step::Move(at));
            }
            let from = if order.is_ascii_lowercase() {
                at
            } else {
                (0.0, 0.0)
            };
            let mirrored = |of: &[u8]| match of.contains(&kind) {
                true => (2.0 * at.0 - bend.0, 2.0 * at.1 - bend.1),
                false => at,
            };
            let plain = order.to_ascii_lowercase();
            match plain {
                b'm' => {
                    at = n.spot(from)?;
                    start = at;
                    self.0.push(Step::Move(at));
                    // What follows without an order of its own are lines.
                    order = if order == b'm' { b'l' } else { b'L' };
                }
                b'l' => {
                    at = n.spot(from)?;
                    self.0.push(Step::Line(at));
                }
                b'h' => {
                    at.0 = n.next()? + from.0;
                    self.0.push(Step::Line(at));
                }
                b'v' => {
                    at.1 = n.next()? + from.1;
                    self.0.push(Step::Line(at));
                }
                b'c' | b's' => {
                    let one = match plain {
                        b'c' => n.spot(from)?,
                        _ => mirrored(b"cs"),
                    };
                    bend = n.spot(from)?;
                    at = n.spot(from)?;
                    self.0.push(Step::Curve(one, bend, at));
                }
                b'q' | b't' => {
                    let one = match plain {
                        b'q' => n.spot(from)?,
                        _ => mirrored(b"qt"),
                    };
                    let to = n.spot(from)?;
                    self.bow(at, one, to);
                    (bend, at) = (one, to);
                }
                b'a' => {
                    let round = (n.next()?.abs(), n.next()?.abs());
                    let turn = n.next()?;
                    let (large, sweep) = (n.flag()?, n.flag()?);
                    let to = n.spot(from)?;
                    self.arc(at, round, turn, (large, sweep), to);
                    at = to;
                }
                b'z' => {
                    self.0.push(Step::Close);
                    at = start;
                }
                _ => return None,
            }
            kind = plain;
        }
    }

    /// A curve with one bend, as one with two.
    fn bow(&mut self, from: Spot, bend: Spot, to: Spot) {
        let near = |a: Spot| {
            (
                a.0 + (bend.0 - a.0) * 2.0 / 3.0,
                a.1 + (bend.1 - a.1) * 2.0 / 3.0,
            )
        };
        self.0.push(Step::Curve(near(from), near(to), to));
    }

    /// Part of an ellipse (SVG 2, B.2.4), in curves of at most a quarter each.
    fn arc(&mut self, from: Spot, round: Spot, turn: f32, (large, sweep): (bool, bool), to: Spot) {
        let (mut rx, mut ry) = round;
        if from == to {
            return;
        }
        if rx < 1e-6 || ry < 1e-6 {
            self.0.push(Step::Line(to));
            return;
        }
        let (sin, cos) = sin_cos(turn);
        // Half the way between them, seen along the axes of the ellipse.
        let half = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
        let x = cos * half.0 + sin * half.1;
        let y = -sin * half.0 + cos * half.1;
        let far = (x / rx) * (x / rx) + (y / ry) * (y / ry);
        if far > 1.0 {
            // Too small to reach: as large as it must be.
            rx *= sqrt(far);
            ry *= sqrt(far);
        }
        // From here on in a circle of size one, around the middle of the two.
        let (px, py) = (x / rx, y / ry);
        let long = px * px + py * py;
        let off = sqrt((1.0 - long).max(0.0) / long.max(1e-12));
        let off = if large == sweep { -off } else { off };
        let (cx, cy) = (off * py, -off * px);
        let (mut a, b) = ((px - cx, py - cy), (-px - cx, -py - cy));
        let middle = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
        let place = |(u, v): Spot| {
            let (u, v) = ((u + cx) * rx, (v + cy) * ry);
            (cos * u - sin * v + middle.0, sin * u + cos * v + middle.1)
        };
        let way = if sweep { 1.0 } else { -1.0 };
        // Quarter turns, as long as the end is not within the next.
        for _ in 0..4 {
            let next = (-a.1 * way, a.0 * way);
            let ahead = (a.0 * b.1 - a.1 * b.0) * way;
            let along = a.0 * b.0 + a.1 * b.1;
            // Less than a quarter is left; at the first step of a large one there is more.
            if ahead >= -1e-6 && along >= -1e-6 {
                break;
            }
            self.bend(a, next, way, &place);
            a = next;
        }
        self.bend(a, b, way, &place);
        if let Some(Step::Curve(.., end)) = self.0.last_mut() {
            *end = to;
        }
    }

    /// The part of a circle of size one from `a` to `b`, at most a quarter of it.
    fn bend(&mut self, a: Spot, b: Spot, way: f32, place: &dyn Fn(Spot) -> Spot) {
        // 4/3 · tan(θ/4), by the halves of the cosine.
        let cos = (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0);
        let half = sqrt((1.0 + cos) / 2.0);
        let quarter = sqrt((1.0 + half) / 2.0);
        let k = 4.0 / 3.0 * sqrt((1.0 - half) / 2.0) / quarter.max(1e-6) * way;
        let one = (a.0 - k * a.1, a.1 + k * a.0);
        let two = (b.0 + k * b.1, b.1 - k * b.0);
        self.0.push(Step::Curve(place(one), place(two), place(b)));
    }

    pub fn rect(x: f32, y: f32, w: f32, h: f32, (rx, ry): Spot) -> Self {
        if w <= 0.0 || h <= 0.0 {
            return Outline::default();
        }
        let (rx, ry) = (rx.clamp(0.0, w / 2.0), ry.clamp(0.0, h / 2.0));
        let mut out = Outline(Vec::from([Step::Move((x + rx, y))]));
        let (right, low) = (x + w, y + h);
        if rx <= 0.0 || ry <= 0.0 {
            let all = [(right, y), (right, low), (x, low)];
            out.0[0] = Step::Move((x, y));
            out.0.extend(all.map(Step::Line));
        } else {
            for (side, corner) in [
                ((right - rx, y), (right, y + ry)),
                ((right, low - ry), (right - rx, low)),
                ((x + rx, low), (x, low - ry)),
                ((x, y + ry), (x + rx, y)),
            ] {
                out.0.push(Step::Line(side));
                out.arc(side, (rx, ry), 0.0, (false, true), corner);
            }
        }
        out.0.push(Step::Close);
        out
    }

    pub fn ellipse((x, y): Spot, rx: f32, ry: f32) -> Self {
        if rx <= 0.0 || ry <= 0.0 {
            return Outline::default();
        }
        let mut out = Outline(Vec::from([Step::Move((x + rx, y))]));
        let ends = [(x, y + ry), (x - rx, y), (x, y - ry), (x + rx, y)];
        let mut from = (x + rx, y);
        for to in ends {
            out.arc(from, (rx, ry), 0.0, (false, true), to);
            from = to;
        }
        out.0.push(Step::Close);
        out
    }

    /// The corners in a `points`, one line through them all.
    pub fn points(text: &str, closed: bool) -> Self {
        let mut n = Numbers(text.as_bytes());
        let mut out = Outline::default();
        while let Some(at) = n.spot((0.0, 0.0)) {
            if out.0.len() >= MOST_SPOTS {
                break;
            }
            let first = out.0.is_empty();
            out.0.push(if first {
                Step::Move(at)
            } else {
                Step::Line(at)
            });
        }
        if closed && !out.0.is_empty() {
            out.0.push(Step::Close);
        }
        out
    }

    /// The outline moved by `by` and made straight, nowhere further than three hundredths of
    /// `fine` from where it was.
    pub fn straight(&self, by: Matrix, fine: f32) -> Vec<Chain> {
        let mut all: Vec<Chain> = Vec::new();
        let mut count = 0;
        let mut at = (0.0, 0.0);
        for step in &self.0 {
            if count >= MOST_SPOTS {
                break;
            }
            match *step {
                Step::Move(to) => {
                    at = by.at(to);
                    all.push((Vec::from([at]), false));
                }
                Step::Line(to) => {
                    at = by.at(to);
                    if let Some((spots, _)) = all.last_mut() {
                        spots.push(at);
                    }
                }
                Step::Curve(one, two, to) => {
                    let (one, two, to) = (by.at(one), by.at(two), by.at(to));
                    let Some((spots, _)) = all.last_mut() else {
                        continue;
                    };
                    // How far the bends lie from an even line tells how many parts it takes.
                    let off = |a: Spot, b: Spot, c: Spot| {
                        let (x, y) = (a.0 - 2.0 * b.0 + c.0, a.1 - 2.0 * b.1 + c.1);
                        x * x + y * y
                    };
                    let most = off(at, one, two).max(off(one, two, to));
                    let parts = sqrt(sqrt(most) * 0.75 / (fine * 0.03).max(1e-6));
                    let parts = (parts as usize + 1).min(200);
                    for n in 1..parts {
                        let t = n as f32 / parts as f32;
                        let u = 1.0 - t;
                        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        spots.push((
                            a * at.0 + b * one.0 + c * two.0 + d * to.0,
                            a * at.1 + b * one.1 + c * two.1 + d * to.1,
                        ));
                    }
                    spots.push(to);
                    count += parts;
                    at = to;
                }
                Step::Close => {
                    if let Some((spots, closed)) = all.last_mut() {
                        *closed = true;
                        at = spots[0];
                    }
                }
            }
            count += 1;
        }
        all.retain(|(spots, _)| spots.iter().all(|s| s.0.is_finite() && s.1.is_finite()));
        all
    }

    /// The least box all its corners and bends are in: left, top, right and bottom.
    pub fn bounds(&self) -> Option<[f32; 4]> {
        let mut out: Option<[f32; 4]> = None;
        for (spots, _) in self.straight(Matrix::default(), self.fineness()) {
            for (x, y) in spots {
                let b = out.get_or_insert([x, y, x, y]);
                *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
        out
    }

    /// Fine enough for its size, whatever unit it is written in.
    fn fineness(&self) -> f32 {
        let mut most = 0.0f32;
        for step in &self.0 {
            if let Step::Move(s) | Step::Line(s) | Step::Curve(.., s) = step {
                most = most.max(s.0.abs()).max(s.1.abs());
            }
        }
        (most / 500.0).max(1e-3)
    }
}
