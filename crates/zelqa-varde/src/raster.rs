// SPDX-License-Identifier: Apache-2.0
//! How much of each pixel a shape covers.

use crate::math::{cos, floor, sin, sqrt};
use alloc::vec;
use alloc::vec::Vec;

pub(crate) type Point = (f64, f64);

/// Rows of samples in one row of pixels. Along a row the cover is exact.
const ROWS: i32 = 8;

/// `x' = a x + c y + e`, `y' = b x + d y + f`, as the canvas of a browser has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Transform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Transform {
    pub fn scale(sx: f64, sy: f64) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    pub fn shift(dx: f64, dy: f64) -> Self {
        Self {
            e: dx,
            f: dy,
            ..Self::scale(1.0, 1.0)
        }
    }

    pub fn rotate(radians: f64) -> Self {
        let (s, c) = (sin(radians), cos(radians));
        Self {
            a: c,
            b: s,
            c: -s,
            d: c,
            e: 0.0,
            f: 0.0,
        }
    }

    /// `inner` first, then this one.
    pub fn after(&self, inner: &Self) -> Self {
        let (e, f) = self.apply((inner.e, inner.f));
        Self {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            e,
            f,
        }
    }

    pub fn apply(&self, p: Point) -> Point {
        (
            self.a * p.0 + self.c * p.1 + self.e,
            self.b * p.0 + self.d * p.1 + self.f,
        )
    }

    /// `None` when everything lands on a line.
    pub fn inverse(&self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Self {
            a,
            b,
            c,
            d,
            e: -(a * self.e + c * self.f),
            f: -(b * self.e + d * self.f),
        })
    }

    /// The size of one unit on the screen.
    pub fn size(&self) -> f64 {
        sqrt((self.a * self.d - self.b * self.c).abs())
    }
}

/// One subpath.
#[derive(Debug, Clone, Default)]
pub(crate) struct Line {
    pub points: Vec<Point>,
    pub closed: bool,
}

/// A path of straight pieces, in the app's units. `detail` is how many screen pixels one
/// unit is, so that curves are smooth on a dense screen.
#[derive(Debug, Clone, Default)]
pub(crate) struct Shape {
    pub lines: Vec<Line>,
}

impl Shape {
    pub fn polygon(points: Vec<Point>) -> Self {
        Self {
            lines: vec![Line {
                points,
                closed: true,
            }],
        }
    }

    pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self::polygon(vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
    }

    pub fn ellipse(x: f64, y: f64, rx: f64, ry: f64, detail: f64) -> Self {
        let around = sqrt(rx.max(ry) * detail) * 6.0;
        let steps = (around as usize).clamp(16, 400);
        let point = |i| {
            let a = 2.0 * crate::math::PI * i as f64 / steps as f64;
            (x + rx * cos(a), y + ry * sin(a))
        };
        Self::polygon((0..steps).map(point).collect())
    }

    pub fn move_to(&mut self, p: Point) {
        self.lines.push(Line {
            points: vec![p],
            closed: false,
        });
    }

    fn last(&self) -> Option<Point> {
        let line = self.lines.last()?;
        // After a closed piece the pen is back where that piece began.
        let end = if line.closed {
            line.points.first()
        } else {
            line.points.last()
        };
        end.copied()
    }

    pub fn line_to(&mut self, p: Point) {
        match self.lines.last_mut() {
            Some(line) if !line.closed => line.points.push(p),
            Some(line) => {
                let from = line.points[0];
                self.move_to(from);
                self.line_to(p);
            }
            None => self.move_to(p),
        }
    }

    /// A curve with one or two points that pull at it.
    pub fn curve_to(&mut self, pull: &[Point], to: Point, detail: f64) {
        let from = self.last().unwrap_or(pull[0]);
        if self.lines.is_empty() {
            self.move_to(from);
        }
        let mut length = 0.0;
        let mut at = from;
        for &p in pull.iter().chain([&to]) {
            length += sqrt((p.0 - at.0) * (p.0 - at.0) + (p.1 - at.1) * (p.1 - at.1));
            at = p;
        }
        let steps = ((sqrt(length * detail) * 2.0) as usize).clamp(4, 200);
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let u = 1.0 - t;
            let sum = |a: f64, b: f64, c: f64, d: f64| match pull.len() {
                1 => u * u * a + 2.0 * u * t * b + t * t * d,
                _ => u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d,
            };
            let (p, q) = (pull[0], pull[pull.len() - 1]);
            self.line_to((sum(from.0, p.0, q.0, to.0), sum(from.1, p.1, q.1, to.1)));
        }
    }

    pub fn close(&mut self) {
        if let Some(line) = self.lines.last_mut() {
            line.closed = true;
        }
    }

    pub fn moved(&self, by: &Transform) -> Self {
        let mut out = self.clone();
        for p in out.lines.iter_mut().flat_map(|l| &mut l.points) {
            *p = by.apply(*p);
        }
        out
    }

    /// The outline of this path drawn with a pen `width` wide: butt ends and mitred
    /// corners, as a browser's canvas has them. It is made of pieces that overlap.
    pub fn stroked(&self, width: f64) -> Self {
        let half = width / 2.0;
        let mut out = Shape::default();
        let mut piece = |points: Vec<Point>| {
            // All the same way round, so that no piece cuts a hole in another.
            let mut points = points;
            if area(&points) < 0.0 {
                points.reverse();
            }
            out.lines.push(Line {
                points,
                closed: true,
            });
        };
        for line in &self.lines {
            let mut points = line.points.clone();
            points.dedup();
            if line.closed && points.len() > 1 && points.first() == points.last() {
                points.pop();
            }
            let n = points.len();
            if n < 2 {
                continue;
            }
            let around = line.closed && n > 2;
            let pieces = if around { n } else { n - 1 };
            // The unit vector along each piece.
            let along: Vec<Point> = (0..pieces)
                .map(|i| {
                    let (a, b) = (points[i], points[(i + 1) % n]);
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let length = sqrt(dx * dx + dy * dy).max(1e-12);
                    (dx / length, dy / length)
                })
                .collect();
            for (i, d) in along.iter().enumerate() {
                let (a, b) = (points[i], points[(i + 1) % n]);
                let (nx, ny) = (-d.1 * half, d.0 * half);
                piece(vec![
                    (a.0 + nx, a.1 + ny),
                    (b.0 + nx, b.1 + ny),
                    (b.0 - nx, b.1 - ny),
                    (a.0 - nx, a.1 - ny),
                ]);
            }
            for i in 0..pieces {
                if !around && i + 1 == pieces {
                    break;
                }
                let (d, e) = (along[i], along[(i + 1) % pieces]);
                let p = points[(i + 1) % n];
                let bend = d.0 * e.1 - d.1 * e.0;
                if bend.abs() < 1e-9 {
                    continue;
                }
                // The outer side of the bend.
                let s = if bend > 0.0 { -half } else { half };
                let from = (p.0 - d.1 * s, p.1 + d.0 * s);
                let to = (p.0 - e.1 * s, p.1 + e.0 * s);
                let mut corner = vec![p, from];
                // How far out the two edges meet, against half the width.
                let reach = 2.0 / (1.0 + d.0 * e.0 + d.1 * e.1).max(1e-9);
                if reach <= 100.0 {
                    let mid = (from.0 + to.0 - 2.0 * p.0, from.1 + to.1 - 2.0 * p.1);
                    corner.push((p.0 + mid.0 * reach / 2.0, p.1 + mid.1 * reach / 2.0));
                }
                corner.push(to);
                piece(corner);
            }
        }
        out
    }
}

fn area(points: &[Point]) -> f64 {
    let next = points.iter().cycle().skip(1);
    points
        .iter()
        .zip(next)
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum()
}

/// How much of every pixel in a rectangle is covered, 0 to 255.
#[derive(Debug, Clone, Default)]
pub(crate) struct Mask {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub cover: Vec<u8>,
}

impl Mask {
    pub fn empty(x: i32, y: i32, w: i32, h: i32) -> Self {
        let (w, h) = (w.max(0), h.max(0));
        Self {
            x,
            y,
            w,
            h,
            cover: vec![0; w as usize * h as usize],
        }
    }

    pub fn at(&self, x: i32, y: i32) -> u8 {
        let (x, y) = (x - self.x, y - self.y);
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0;
        }
        self.cover[(y * self.w + x) as usize]
    }

    /// The shape, whose points are screen pixels, as far as it lies within `w` by `h`
    /// grown by `edge` on every side. Every way round counts as inside.
    pub fn of(shape: &Shape, w: i32, h: i32, edge: i32) -> Self {
        let all = || shape.lines.iter().flat_map(|l| &l.points);
        if !all().all(|p| p.0.abs() < 1e7 && p.1.abs() < 1e7) {
            return Self::default();
        }
        let most = |f: fn(&Point) -> f64| all().map(f).fold(f64::NEG_INFINITY, f64::max);
        let least = |f: fn(&Point) -> f64| all().map(f).fold(f64::INFINITY, f64::min);
        if all().next().is_none() {
            return Self::default();
        }
        let x0 = (floor(least(|p| p.0)) as i32).max(-edge);
        let y0 = (floor(least(|p| p.1)) as i32).max(-edge);
        let x1 = (floor(most(|p| p.0)) as i32 + 1).min(w + edge);
        let y1 = (floor(most(|p| p.1)) as i32 + 1).min(h + edge);
        let mut mask = Self::empty(x0, y0, x1 - x0, y1 - y0);
        if mask.cover.is_empty() {
            return mask;
        }
        // Edges by the rows of samples they cross, sorted by the first.
        let mut edges: Vec<(i32, i32, f64, f64, i32)> = Vec::new();
        for line in &shape.lines {
            for (a, b) in line.points.iter().zip(line.points.iter().cycle().skip(1)) {
                let (top, end, way) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
                let row = |y: f64| floor(y * f64::from(ROWS) + 0.5) as i32;
                let (first, last) = (row(top.1).max(y0 * ROWS), row(end.1).min(y1 * ROWS));
                if first < last {
                    let slope = (end.0 - top.0) / (end.1 - top.1);
                    let y = (f64::from(first) + 0.5) / f64::from(ROWS);
                    let x = top.0 + (y - top.1) * slope - f64::from(x0);
                    edges.push((first, last, x, slope / f64::from(ROWS), way));
                }
            }
        }
        edges.sort_by_key(|e| e.0);
        let mut coming = edges.into_iter().peekable();
        let mut live: Vec<(i32, f64, f64, i32)> = Vec::new();
        let width = f64::from(mask.w);
        // The change in cover from the pixel before, and what falls on one pixel alone.
        let mut steps = vec![0f32; mask.w as usize + 1];
        let mut parts = vec![0f32; mask.w as usize + 1];
        for y in 0..mask.h {
            steps.fill(0.0);
            parts.fill(0.0);
            for row in (y + y0) * ROWS..(y + y0 + 1) * ROWS {
                live.retain(|e| e.0 > row);
                while let Some(e) = coming.next_if(|e| e.0 <= row) {
                    live.push((e.1, e.2, e.3, e.4));
                }
                live.sort_by(|a, b| a.1.total_cmp(&b.1));
                let (mut wind, mut from) = (0, 0.0);
                for e in &mut live {
                    let x = e.1.clamp(0.0, width);
                    if wind == 0 {
                        from = x;
                    }
                    wind += e.3;
                    if wind == 0 && x > from {
                        span(&mut steps, &mut parts, from, x);
                    }
                    e.1 += e.2;
                }
            }
            let line = &mut mask.cover[(y * mask.w) as usize..][..mask.w as usize];
            let mut level = 0f32;
            for ((out, step), part) in line.iter_mut().zip(&steps).zip(&parts) {
                level += step;
                let cover = (level + part) * (255.0 / ROWS as f32) + 0.5;
                *out = cover.clamp(0.0, 255.0) as u8;
            }
        }
        mask
    }

    /// Three passes of a box are close to a Gaussian of `sigma` pixels.
    pub fn blur(&mut self, sigma: f64) {
        let radius = ((sqrt(4.0 * sigma * sigma + 1.0) - 1.0) / 2.0 + 0.5) as usize;
        if radius == 0 {
            return;
        }
        let (w, h) = (self.w as usize, self.h as usize);
        let mut line = vec![0u8; w.max(h)];
        for _ in 0..3 {
            for y in 0..h {
                soften(&mut self.cover, y * w, 1, w, radius, &mut line);
            }
            for x in 0..w {
                soften(&mut self.cover, x, w, h, radius, &mut line);
            }
        }
    }
}

/// Adds one row of samples that is covered from `a` to `b`.
fn span(steps: &mut [f32], parts: &mut [f32], a: f64, b: f64) {
    let (first, last) = (a as usize, b as usize);
    if first == last {
        parts[first] += (b - a) as f32;
        return;
    }
    parts[first] += (first as f64 + 1.0 - a) as f32;
    parts[last] += (b - last as f64) as f32;
    steps[first + 1] += 1.0;
    steps[last] -= 1.0;
}

/// Replaces `n` values that lie `stride` apart by the mean of those around them.
fn soften(v: &mut [u8], from: usize, stride: usize, n: usize, radius: usize, copy: &mut [u8]) {
    for (i, c) in copy[..n].iter_mut().enumerate() {
        *c = v[from + i * stride];
    }
    let size = 2 * radius as u32 + 1;
    let mut sum: u32 = copy[..n.min(radius)].iter().map(|&c| u32::from(c)).sum();
    for i in 0..n {
        if i + radius < n {
            sum += u32::from(copy[i + radius]);
        }
        if i > radius {
            sum -= u32::from(copy[i - radius - 1]);
        }
        v[from + i * stride] = ((sum + size / 2) / size) as u8;
    }
}
