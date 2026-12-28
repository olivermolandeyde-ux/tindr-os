// SPDX-License-Identifier: Apache-2.0
//! What is done to a box and all in it when it has been painted by itself: `filter`,
//! `clip-path` and `mix-blend-mode` (Filter Effects 1, Masking 1, Compositing 1).

use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;

use super::blend::{angle, turned};
use super::look::Place;
use super::sheet::split_top;
use super::value::{Ink, Len, Units, ink, length, number, round};

/// One, as the numbers of [`Filter`] count.
const ONE: f32 = 65_536.0;

/// One thing that is done to the colours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    /// Red, green and blue anew: how much of each of the three, and what is added.
    Mixed([[i32; 4]; 3]),
    /// How much of it is seen.
    Seen(i32),
    /// How far each point is spread, in CSS pixels.
    Blur(i32),
    Shadow {
        by: (i32, i32),
        blur: i32,
        ink: Ink,
    },
}

/// How it goes together with what is behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mix {
    #[default]
    Over,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    Dodge,
    Burn,
    Hard,
    Soft,
    Difference,
    Exclusion,
    /// Those that take the hue, the strength or the light of one from the other.
    Hue,
    Saturation,
    Colour,
    Light,
}

impl Mix {
    pub fn read(text: &str) -> Option<Mix> {
        Some(match text {
            "normal" => Mix::Over,
            "multiply" => Mix::Multiply,
            "screen" | "plus-lighter" => Mix::Screen,
            "overlay" => Mix::Overlay,
            "darken" => Mix::Darken,
            "lighten" => Mix::Lighten,
            "color-dodge" => Mix::Dodge,
            "color-burn" => Mix::Burn,
            "hard-light" => Mix::Hard,
            "soft-light" => Mix::Soft,
            "difference" => Mix::Difference,
            "exclusion" => Mix::Exclusion,
            "hue" => Mix::Hue,
            "saturation" => Mix::Saturation,
            "color" => Mix::Colour,
            "luminosity" => Mix::Light,
            _ => return None,
        })
    }

    /// `own` on `behind`, each red, green and blue.
    pub fn of(self, behind: [u8; 3], own: [u8; 3]) -> [u8; 3] {
        let part = |v: u8| f32::from(v) / 255.0;
        let (b, s) = (behind.map(part), own.map(part));
        let light = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        let span = |c: [f32; 3]| {
            let (low, high) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
            (low, high)
        };
        // As light as `to`, and none of its colours past what can be shown.
        let lit = |c: [f32; 3], to: f32| {
            let more = to - light(c);
            let c = c.map(|v| v + more);
            let (low, high) = span(c);
            let c = match low < 0.0 {
                true => c.map(|v| to + (v - to) * to / (to - low)),
                false => c,
            };
            match high > 1.0 {
                true => c.map(|v| to + (v - to) * (1.0 - to) / (high - to)),
                false => c,
            }
        };
        let strong = |c: [f32; 3], to: f32| {
            let (low, high) = span(c);
            c.map(|v| match high > low {
                true => (v - low) * to / (high - low),
                false => 0.0,
            })
        };
        let strength = |c: [f32; 3]| span(c).1 - span(c).0;
        let whole = match self {
            Mix::Hue => Some(lit(strong(s, strength(b)), light(b))),
            Mix::Saturation => Some(lit(strong(b, strength(s)), light(b))),
            Mix::Colour => Some(lit(s, light(b))),
            Mix::Light => Some(lit(b, light(s))),
            _ => None,
        };
        let mut out = [0; 3];
        for n in 0..3 {
            let v = whole.map_or_else(|| self.one(b[n], s[n]), |w| w[n]);
            out[n] = round(v.clamp(0.0, 1.0) * 255.0) as u8;
        }
        out
    }

    fn one(self, b: f32, s: f32) -> f32 {
        let hard = |b: f32, s: f32| match s <= 0.5 {
            true => 2.0 * b * s,
            false => 1.0 - 2.0 * (1.0 - b) * (1.0 - s),
        };
        match self {
            Mix::Multiply => b * s,
            Mix::Screen => b + s - b * s,
            Mix::Overlay => hard(s, b),
            Mix::Hard => hard(b, s),
            Mix::Darken => b.min(s),
            Mix::Lighten => b.max(s),
            Mix::Dodge if b == 0.0 => 0.0,
            Mix::Dodge => (b / (1.0 - s).max(1e-6)).min(1.0),
            Mix::Burn if b >= 1.0 => 1.0,
            Mix::Burn => 1.0 - ((1.0 - b) / s.max(1e-6)).min(1.0),
            Mix::Soft if s <= 0.5 => b - (1.0 - 2.0 * s) * b * (1.0 - b),
            Mix::Soft => {
                let d = match b <= 0.25 {
                    true => ((16.0 * b - 12.0) * b + 4.0) * b,
                    false => zelqa_gfx::isqrt((b * 1e12) as i64) as f32 / 1e6,
                };
                b + (2.0 * s - 1.0) * (d - b)
            }
            Mix::Difference => (b - s).max(s - b),
            Mix::Exclusion => b + s - 2.0 * b * s,
            _ => s,
        }
    }
}

/// The part of a box that is kept.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Polygon(Vec<(Len, Len)>, bool),
    /// How far it reaches, and where its middle is.
    Circle(Reach, [Place; 2]),
    Ellipse(Reach, Reach, [Place; 2]),
    /// From each side, and how round its corners are.
    Inset([Len; 4], Len),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reach {
    Near,
    Far,
    Said(Len),
}

/// All that is done to a box when it has been painted, as its look has it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Finish {
    pub filters: Vec<Filter>,
    pub shape: Option<Shape>,
    pub mix: Mix,
}

impl Finish {
    pub fn is_none(&self) -> bool {
        self.filters.is_empty() && self.shape.is_none() && self.mix == Mix::Over
    }

    /// For a box this large.
    pub fn laid(&self, (w, h): (i32, i32)) -> Rc<Done> {
        Rc::new(Done {
            filters: self.filters.clone(),
            shape: self.shape.as_ref().map(|s| s.outline(w, h)),
            uneven: matches!(self.shape, Some(Shape::Polygon(_, true))),
            mix: self.mix,
        })
    }
}

/// As [`Finish`], with the shape as points from the corner of the box, in 256ths.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Done {
    pub filters: Vec<Filter>,
    pub shape: Option<Vec<(i32, i32)>>,
    /// What the outline goes round twice is outside again.
    pub uneven: bool,
    pub mix: Mix,
}

impl Done {
    /// How far outside itself it reaches: to the left, up, right and down.
    pub fn reach(&self) -> [i32; 4] {
        let mut out = [0; 4];
        for f in &self.filters {
            match f {
                Filter::Blur(by) => out = out.map(|v| v + 3 * by),
                Filter::Shadow { by, blur, .. } => {
                    let more = [-by.0, -by.1, by.0, by.1].map(|v| (v + 3 * blur).max(0));
                    for (out, more) in out.iter_mut().zip(more) {
                        *out += more;
                    }
                }
                _ => {}
            }
        }
        out
    }
}

impl Shape {
    pub fn read(value: &str, units: &Units) -> Option<Shape> {
        // It may say which box it is counted from after it.
        let (kind, rest) = value.split_once('(')?;
        let inner = &rest[..rest.rfind(')')?];
        let len = |v: &str| length(v.trim(), units).filter(|l| !l.is_auto());
        let halves = |inner: &str| {
            let (size, at) = match inner.split_once("at ") {
                Some((size, at)) => (size.trim().to_string(), super::look::placed_at(at, units)),
                None => (
                    inner.trim().to_string(),
                    super::look::placed_at("center", units),
                ),
            };
            (size, at)
        };
        use alloc::string::ToString;
        let reach = |word: &str| match word {
            "closest-side" | "" => Some(Reach::Near),
            "farthest-side" => Some(Reach::Far),
            _ => len(word).map(Reach::Said),
        };
        match kind.trim() {
            "polygon" => {
                let mut parts = split_top(inner, ',');
                let rule = parts[0].trim();
                let uneven = rule == "evenodd";
                if uneven || rule == "nonzero" {
                    parts.remove(0);
                }
                let mut points = Vec::new();
                for part in parts.iter().take(2000) {
                    let words = split_top(part, ' ');
                    let [x, y] = words[..] else {
                        return None;
                    };
                    points.push((len(x)?, len(y)?));
                }
                (!points.is_empty()).then_some(Shape::Polygon(points, uneven))
            }
            "circle" => {
                let (size, at) = halves(inner);
                Some(Shape::Circle(reach(&size)?, at))
            }
            "ellipse" => {
                let (size, at) = halves(inner);
                let mut words = split_top(&size, ' ').into_iter();
                let across = reach(words.next().unwrap_or(""))?;
                let down = reach(words.next().unwrap_or(""))?;
                Some(Shape::Ellipse(across, down, at))
            }
            "inset" => {
                let (sides, corners) = inner.split_once("round").unwrap_or((inner, "0"));
                let all: Option<Vec<Len>> = split_top(sides, ' ').into_iter().map(len).collect();
                let all = all?;
                let first = all.first()?;
                let part = |n: usize, or: usize| {
                    let own = all.get(n).or(all.get(or));
                    own.unwrap_or(first).clone()
                };
                let round = split_top(corners, ' ').first().and_then(|w| len(w));
                Some(Shape::Inset(
                    [part(0, 0), part(1, 0), part(2, 0), part(3, 1)],
                    round.unwrap_or(Len::ZERO),
                ))
            }
            _ => None,
        }
    }

    fn outline(&self, w: i32, h: i32) -> Vec<(i32, i32)> {
        let (fw, fh) = (w as f32, h as f32);
        let fp = |v: f32| (v * 256.0).clamp(-1e8, 1e8) as i32;
        // All the way round a point, or a quarter of it.
        let round = |(x, y): (f32, f32), (rx, ry): (f32, f32), from: f32, to: f32| {
            let steps = 64;
            (0..=steps).map(move |n| {
                let (sine, cosine) = turned(from + (to - from) * n as f32 / steps as f32);
                (fp(x + rx * sine), fp(y - ry * cosine))
            })
        };
        match self {
            Shape::Polygon(points, _) => {
                let each = points
                    .iter()
                    .map(|(x, y)| (fp(x.exact(fw)), fp(y.exact(fh))));
                each.collect()
            }
            Shape::Circle(reach, at) => {
                let (x, y) = (at[0].of(w, 0) as f32, at[1].of(h, 0) as f32);
                let sides = [x, fw - x, y, fh - y].map(|v| v.max(-v));
                let r = match reach {
                    Reach::Near => sides.into_iter().fold(f32::MAX, f32::min),
                    Reach::Far => sides.into_iter().fold(0.0, f32::max),
                    // A share is of the way between two corners, by the root of two.
                    Reach::Said(len) => {
                        let long = zelqa_gfx::isqrt(((fw * fw + fh * fh) * 128.0) as i64);
                        len.exact(long as f32 / 16.0)
                    }
                };
                round((x, y), (r, r), 0.0, 360.0).collect()
            }
            Shape::Ellipse(across, down, at) => {
                let (x, y) = (at[0].of(w, 0) as f32, at[1].of(h, 0) as f32);
                let one = |reach: &Reach, at: f32, whole: f32| {
                    let (a, b) = (at.max(-at), (whole - at).max(at - whole));
                    match reach {
                        Reach::Near => a.min(b),
                        Reach::Far => a.max(b),
                        Reach::Said(len) => len.exact(whole),
                    }
                };
                let (rx, ry) = (one(across, x, fw), one(down, y, fh));
                round((x, y), (rx, ry), 0.0, 360.0).collect()
            }
            Shape::Inset(sides, corner) => {
                let (top, low) = (sides[0].exact(fh), fh - sides[2].exact(fh));
                let (left, right) = (sides[3].exact(fw), fw - sides[1].exact(fw));
                if low <= top || right <= left {
                    return vec![(0, 0)];
                }
                let r = corner.exact(fw).max(0.0);
                let r = r.min((right - left) / 2.0).min((low - top) / 2.0);
                let corners = [
                    (right - r, top + r, 0.0),
                    (right - r, low - r, 90.0),
                    (left + r, low - r, 180.0),
                    (left + r, top + r, 270.0),
                ];
                let each = corners
                    .into_iter()
                    .flat_map(|(x, y, from)| round((x, y), (r, r), from, from + 90.0));
                each.collect()
            }
        }
    }
}

/// The list `filter` says; `None` where some of it cannot be read.
pub fn filters(value: &str, units: &Units, current: Ink) -> Option<Vec<Filter>> {
    if value == "none" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for part in split_top(value, ' ').into_iter().take(32) {
        let (kind, inner) = part.split_once('(')?;
        let inner = inner.strip_suffix(')')?.trim();
        let share = |or: f32| match inner.is_empty() {
            true => Some(or),
            false => number(inner).and_then(|(v, unit)| match unit {
                "%" => Some(v / 100.0),
                "" => Some(v),
                _ => None,
            }),
        };
        let blur_of = |len: Len| round(len.exact(0.0)).clamp(0, 200);
        // Three rows from how much of its own each keeps, and how light the three are.
        let mixed = |rows: [[f32; 4]; 3]| {
            let to = |v: f32| (v * ONE).clamp(-1e9, 1e9) as i32;
            Filter::Mixed(rows.map(|r| r.map(to)))
        };
        let toward = |light: [f32; 3], s: f32| {
            let row = |n: usize| {
                let of = |m: usize| light[m] * (1.0 - s) + if n == m { s } else { 0.0 };
                [of(0), of(1), of(2), 0.0]
            };
            mixed([row(0), row(1), row(2)])
        };
        let even = |by: f32, more: f32| {
            mixed([
                [by, 0.0, 0.0, more],
                [0.0, by, 0.0, more],
                [0.0, 0.0, by, more],
            ])
        };
        const LIGHT: [f32; 3] = [0.2126, 0.7152, 0.0722];
        out.push(match kind {
            "blur" if inner.is_empty() => Filter::Blur(0),
            "blur" => Filter::Blur(blur_of(length(inner, units)?)),
            "brightness" => even(share(1.0)?.max(0.0), 0.0),
            "contrast" => {
                let by = share(1.0)?.max(0.0);
                even(by, 0.5 - 0.5 * by)
            }
            "invert" => {
                let by = share(1.0)?.clamp(0.0, 1.0);
                even(1.0 - 2.0 * by, by)
            }
            "opacity" => Filter::Seen((share(1.0)?.clamp(0.0, 1.0) * ONE) as i32),
            "grayscale" => toward(LIGHT, 1.0 - share(1.0)?.clamp(0.0, 1.0)),
            "saturate" => toward(LIGHT, share(1.0)?.max(0.0)),
            "sepia" => {
                let s = 1.0 - share(1.0)?.clamp(0.0, 1.0);
                let old = [
                    [0.393, 0.769, 0.189],
                    [0.349, 0.686, 0.168],
                    [0.272, 0.534, 0.131],
                ];
                let row = |n: usize| {
                    let of = |m: usize| old[n][m] * (1.0 - s) + if n == m { s } else { 0.0 };
                    [of(0), of(1), of(2), 0.0]
                };
                mixed([row(0), row(1), row(2)])
            }
            "hue-rotate" => {
                let (s, c) = turned(if inner.is_empty() { 0.0 } else { angle(inner)? });
                let row = |a: [f32; 3], b: [f32; 3], d: [f32; 3]| {
                    let of = |n: usize| a[n] + c * b[n] + s * d[n];
                    [of(0), of(1), of(2), 0.0]
                };
                let light = [0.213, 0.715, 0.072];
                mixed([
                    row(light, [0.787, -0.715, -0.072], [-0.213, -0.715, 0.928]),
                    row(light, [-0.213, 0.285, -0.072], [0.143, 0.140, -0.283]),
                    row(light, [-0.213, -0.715, 0.928], [-0.787, 0.715, 0.072]),
                ])
            }
            "drop-shadow" => {
                let (mut sizes, mut said) = (Vec::new(), current);
                for word in split_top(inner, ' ') {
                    match length(word, units) {
                        Some(len) => sizes.push(round(len.exact(0.0)).clamp(-400, 400)),
                        None => said = ink(word, current)?,
                    }
                }
                let [x, y, ..] = sizes[..] else {
                    return None;
                };
                Filter::Shadow {
                    by: (x, y),
                    blur: sizes.get(2).copied().unwrap_or(0).clamp(0, 200),
                    ink: said,
                }
            }
            // One that is drawn elsewhere on the page is not followed.
            _ => return None,
        });
    }
    Some(out)
}

/// A picture of its own: blue, green, red and how much it covers, multiplied by the last.
#[derive(Debug)]
pub struct Own {
    pub w: i32,
    pub h: i32,
    pub px: Vec<[u8; 4]>,
}

impl Own {
    /// Does `filters` to it, where there are `k` pixels to each of the page.
    pub fn filter(&mut self, filters: &[Filter], k: i32) {
        for f in filters {
            match f {
                Filter::Mixed(rows) => self.mix(rows),
                Filter::Seen(by) => {
                    for px in &mut self.px {
                        *px = px.map(|v| ((i64::from(v) * i64::from(*by) + 32_768) >> 16) as u8);
                    }
                }
                Filter::Blur(by) => self.blur(by * k),
                Filter::Shadow { by, blur, ink } => {
                    let mut own = Own {
                        w: self.w,
                        h: self.h,
                        px: vec![[0; 4]; self.px.len()],
                    };
                    let Ink { r, g, b, a } = *ink;
                    for y in 0..self.h {
                        for x in 0..self.w {
                            let covers = self.at(x - by.0 * k, y - by.1 * k)[3];
                            let part = |v: u8, w: u8| (u32::from(v) * u32::from(w) + 127) / 255;
                            let covers = part(covers, a) as u8;
                            let one = [b, g, r, 255].map(|v| part(v, covers) as u8);
                            own.px[(y * self.w + x) as usize] = one;
                        }
                    }
                    own.blur(blur * k);
                    for (px, under) in self.px.iter_mut().zip(own.px) {
                        let left = 255 - u32::from(px[3]);
                        for (px, under) in px.iter_mut().zip(under) {
                            *px = (u32::from(*px) + (u32::from(under) * left + 127) / 255) as u8;
                        }
                    }
                }
            }
        }
    }

    fn at(&self, x: i32, y: i32) -> [u8; 4] {
        match x >= 0 && y >= 0 && x < self.w && y < self.h {
            true => self.px[(y * self.w + x) as usize],
            false => [0; 4],
        }
    }

    fn mix(&mut self, rows: &[[i32; 4]; 3]) {
        for px in &mut self.px {
            let covers = i64::from(px[3]);
            let [b, g, r] = [px[0], px[1], px[2]].map(i64::from);
            for (n, row) in rows.iter().enumerate() {
                let [x, y, z, more] = row.map(i64::from);
                let v = (x * r + y * g + z * b + more * covers + 32_768) >> 16;
                px[2 - n] = v.clamp(0, covers) as u8;
            }
        }
    }

    /// Spreads each point as far as `by` says: three times the mean of what is near is
    /// hard to tell from the true curve.
    pub fn blur(&mut self, by: i32) {
        if by <= 0 {
            return;
        }
        // How wide each of the three is for a curve of this width.
        let wide = (by as f32 * 1.88 + 0.5) as i32;
        let (w, h) = (self.w as usize, self.h as usize);
        let sides = match wide % 2 == 1 {
            true => [(wide / 2, wide / 2); 3],
            false => {
                let half = wide / 2;
                [(half, half - 1), (half - 1, half), (half, half)]
            }
        };
        let mut line = Vec::new();
        for (before, after) in sides {
            for y in 0..h {
                spread(&mut self.px, (y * w, 1, w), (before, after), &mut line);
            }
            for x in 0..w {
                spread(&mut self.px, (x, w, h), (before, after), &mut line);
            }
        }
    }

    /// Keeps only what is inside `points`, in 256ths of a pixel of its own.
    pub fn keep(&mut self, points: &[(i32, i32)], uneven: bool) {
        const TIMES: i32 = 4;
        let mut row = vec![0u16; self.w as usize];
        let mut crossed: Vec<(i32, i32)> = Vec::new();
        for y in 0..self.h {
            row.fill(0);
            for n in 0..TIMES {
                let at = y * 256 + (2 * n + 1) * 256 / (2 * TIMES);
                crossed.clear();
                for (n, a) in points.iter().enumerate() {
                    let b = &points[(n + 1) % points.len()];
                    if (a.1 <= at) == (b.1 <= at) {
                        continue;
                    }
                    let part = i64::from(at - a.1) * i64::from(b.0 - a.0) / i64::from(b.1 - a.1);
                    crossed.push((a.0 + part as i32, if a.1 < b.1 { 1 } else { -1 }));
                }
                crossed.sort_unstable();
                let mut round = 0;
                for pair in 0..crossed.len().saturating_sub(1) {
                    round += if uneven { 1 } else { crossed[pair].1 };
                    let inside = if uneven { round % 2 != 0 } else { round != 0 };
                    if inside {
                        let end = self.w * 256;
                        let (from, to) = (crossed[pair].0, crossed[pair + 1].0);
                        let (from, to) = (from.clamp(0, end), to.clamp(0, end));
                        for x in from / 256..(to + 255) / 256 {
                            let own = (to.min(x * 256 + 256) - from.max(x * 256)).max(0);
                            row[x as usize] += own as u16;
                        }
                    }
                }
            }
            let from = (y * self.w) as usize;
            for (px, own) in self.px[from..].iter_mut().zip(&row) {
                let own = u32::from(*own).min(256 * TIMES as u32);
                if own < 1024 {
                    *px = px.map(|v| ((u32::from(v) * own + 512) / 1024) as u8);
                }
            }
        }
    }
}

/// One line of points, each made the mean of those `before` and `after` it.
fn spread(
    px: &mut [[u8; 4]],
    (from, step, count): (usize, usize, usize),
    (before, after): (i32, i32),
    line: &mut Vec<[u8; 4]>,
) {
    line.clear();
    line.extend((0..count).map(|n| px[from + n * step]));
    let wide = (before + after + 1) as u32;
    let mut sum = [0u32; 4];
    let add = |sum: &mut [u32; 4], at: i32, more: bool| {
        if let Some(px) = usize::try_from(at).ok().and_then(|at| line.get(at)) {
            for (sum, v) in sum.iter_mut().zip(px) {
                match more {
                    true => *sum += u32::from(*v),
                    false => *sum -= u32::from(*v),
                }
            }
        }
    };
    for n in 0..after {
        add(&mut sum, n, true);
    }
    for n in 0..count as i32 {
        add(&mut sum, n + after, true);
        px[from + n as usize * step] = sum.map(|v| ((v + wide / 2) / wide) as u8);
        add(&mut sum, n - before, false);
    }
}
