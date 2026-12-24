// SPDX-License-Identifier: Apache-2.0
//! Draws a `Lerret`: a list of drawing commands, as `docs/tindr-api.md` in the Varde
//! repository describes them. An unknown or broken command is skipped, never more.

use crate::material::{self, Material};
use crate::math::{PI, floor, turn};
use crate::raster::{Mask, Shape, Transform};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_design::type_scale as ts;
use zelqa_gfx::{Canvas, FP, Family, Rect, Style, TextFace, Typeface, system_fonts};

const DEFAULT: (i32, i32) = (300, 150);
const MAX_SIDE: f64 = 2000.0;
/// `save` deeper than this is not kept.
const MAX_SAVED: usize = 64;

/// Red, green, blue and how opaque it is.
type Ink = [u8; 4];

/// A finished picture: `0xAARRGGBB` with the colours already multiplied by the alpha.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picture {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

fn parts(commands: &str) -> impl Iterator<Item = &str> {
    let all = commands.split([';', '\n']).map(str::trim);
    all.filter(|p| !p.is_empty())
}

/// How large the canvas is, in the app's units.
pub fn size(commands: &str) -> (i32, i32) {
    let mut size = DEFAULT;
    for part in parts(commands) {
        let words: Vec<&str> = part.split_whitespace().collect();
        if words[0] == "size"
            && let (Some(w), Some(h)) = (number(&words, 1), number(&words, 2))
            && w > 0.0
            && h > 0.0
        {
            size = (w.min(MAX_SIDE) as i32, h.min(MAX_SIDE) as i32);
        }
    }
    (size.0.max(1), size.1.max(1))
}

fn number(words: &[&str], i: usize) -> Option<f64> {
    let n: f64 = words.get(i)?.parse().ok()?;
    n.is_finite().then_some(n)
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
fn colour(word: &str) -> Option<Ink> {
    let hex = word.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        3 => Some([
            (v >> 8 & 15) as u8 * 17,
            (v >> 4 & 15) as u8 * 17,
            (v & 15) as u8 * 17,
            255,
        ]),
        6 => Some([(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]),
        8 => Some([(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8]),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
enum Way {
    /// From one point to another.
    Line(f64, f64, f64, f64),
    /// Out from a point to a radius.
    Ring(f64, f64, f64),
    /// Around a point, from an angle in turns.
    Around(f64, f64, f64),
}

#[derive(Debug)]
struct Gradient {
    way: Way,
    stops: Vec<(f64, Ink)>,
}

impl Gradient {
    fn new(way: Way, words: &[&str]) -> Option<Rc<Self>> {
        let mut stops: Vec<(f64, Ink)> = Vec::new();
        for pair in words.as_chunks::<2>().0 {
            let at = number(pair, 0)?.clamp(0.0, 1.0);
            stops.push((at, colour(pair[1])?));
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        (!stops.is_empty()).then(|| Rc::new(Self { way, stops }))
    }

    fn at(&self, x: f64, y: f64) -> Ink {
        let t = match self.way {
            Way::Line(x1, y1, x2, y2) => {
                let (dx, dy) = (x2 - x1, y2 - y1);
                let long = dx * dx + dy * dy;
                if long == 0.0 {
                    return [0; 4];
                }
                ((x - x1) * dx + (y - y1) * dy) / long
            }
            Way::Ring(cx, cy, r) => {
                let (dx, dy) = (x - cx, y - cy);
                crate::math::sqrt(dx * dx + dy * dy) / r.max(1e-9)
            }
            Way::Around(cx, cy, from) => {
                let t = turn(x - cx, y - cy) - from;
                t - floor(t)
            }
        };
        let after = self.stops.iter().position(|s| s.0 > t);
        match after {
            Some(0) => self.stops[0].1,
            None => self.stops[self.stops.len() - 1].1,
            Some(i) => {
                let (a, b) = (self.stops[i - 1], self.stops[i]);
                let part = (t - a.0) / (b.0 - a.0);
                core::array::from_fn(|c| {
                    let (from, to) = (f64::from(a.1[c]), f64::from(b.1[c]));
                    (from + (to - from) * part + 0.5) as u8
                })
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Fill {
    None,
    Plain(Ink),
    Blend(Rc<Gradient>),
}

#[derive(Debug, Clone, Copy)]
struct Shadow {
    ink: Ink,
    blur: f64,
    dx: f64,
    dy: f64,
}

/// What `save` keeps.
#[derive(Debug, Clone)]
struct State {
    transform: Transform,
    clip: Option<Rc<Mask>>,
    shadow: Option<Shadow>,
    alpha: f64,
    erase: bool,
    bold: bool,
    /// `font mono`: every letter as wide as the next.
    mono: bool,
}

struct Drawing {
    out: Picture,
    k: f64,
    now: State,
    saved: Vec<State>,
    fill: Fill,
    gradient: Option<Rc<Gradient>>,
    stroke: Option<Ink>,
    pen: f64,
    /// What the shapes are made of, when the app says they are a liquid.
    material: Option<Material>,
}

/// Draws the commands with `k` screen pixels to each of the app's units.
pub fn draw(commands: &str, k: i32) -> Picture {
    let (w, h) = size(commands);
    let (w, h) = (w * k, h * k);
    let mut d = Drawing {
        out: Picture {
            w,
            h,
            px: vec![0; w as usize * h as usize],
        },
        k: f64::from(k),
        now: State {
            transform: Transform::scale(f64::from(k), f64::from(k)),
            clip: None,
            shadow: None,
            alpha: 1.0,
            erase: false,
            bold: false,
            mono: false,
        },
        saved: Vec::new(),
        fill: Fill::Plain([0, 0, 0, 255]),
        gradient: None,
        stroke: None,
        pen: 1.0,
        material: None,
    };
    for part in parts(commands) {
        let words: Vec<&str> = part.split_whitespace().collect();
        // A command that lacks something is skipped.
        let _ = d.run(&words);
    }
    if let Some(material) = d.material {
        material::liquid(&mut d.out.px, w, h, k, material);
    }
    d.out
}

impl Drawing {
    fn run(&mut self, v: &[&str]) -> Option<()> {
        let n = |i| number(v, i);
        let detail = self.now.transform.size();
        match v[0] {
            "clear" => self.out.px.fill(0),
            "fill" => {
                self.fill = match (v.get(1), &self.gradient) {
                    (Some(&"grad"), Some(g)) => Fill::Blend(g.clone()),
                    (Some(word), _) => Fill::Plain(colour(word)?),
                    (None, _) => Fill::Plain([0, 0, 0, 255]),
                }
            }
            "nofill" => self.fill = Fill::None,
            "stroke" => {
                let ink = v.get(1).map_or(Some([0, 0, 0, 255]), |word| colour(word))?;
                if v.len() > 2 {
                    self.pen = n(2)?.max(0.0);
                }
                self.stroke = Some(ink);
            }
            "nostroke" => self.stroke = None,
            "alpha" => self.now.alpha = n(1)?.clamp(0.0, 1.0),
            "erase" => self.now.erase = v.get(1) != Some(&"off"),
            "lingrad" => self.blend(Way::Line(n(1)?, n(2)?, n(3)?, n(4)?), &v[5..])?,
            "radgrad" => self.blend(Way::Ring(n(1)?, n(2)?, n(3)?.max(0.0)), &v[4..])?,
            "congrad" => self.blend(Way::Around(n(1)?, n(2)?, n(3)? / 360.0), &v[4..])?,
            "shadow" => {
                self.now.shadow = Some(Shadow {
                    ink: colour(v.get(1)?)?,
                    blur: n(2)?.clamp(0.0, 400.0) * self.k,
                    dx: n(3)? * self.k,
                    dy: n(4)? * self.k,
                })
            }
            "noshadow" => self.now.shadow = None,
            "save" if self.saved.len() < MAX_SAVED => self.saved.push(self.now.clone()),
            "restore" => self.now = self.saved.pop()?,
            "translate" => self.turn(Transform::shift(n(1)?, n(2)?)),
            "rotate" => self.turn(Transform::rotate(n(1)? * PI / 180.0)),
            "scale" => self.turn(Transform::scale(n(1)?, n(2)?)),
            "clip" => {
                let shape = Shape::rect(n(1)?, n(2)?, n(3)?, n(4)?).moved(&self.now.transform);
                let mut mask = Mask::of(&shape, self.out.w, self.out.h, 0);
                if let Some(before) = &self.now.clip {
                    keep(&mut mask, before);
                }
                self.now.clip = Some(Rc::new(mask));
            }
            "rect" => self.shape(&Shape::rect(n(1)?, n(2)?, n(3)?, n(4)?)),
            "circle" => {
                let r = n(3)?.max(0.0);
                self.shape(&Shape::ellipse(n(1)?, n(2)?, r, r, detail));
            }
            "ellipse" => {
                let (rx, ry) = (n(3)?.max(0.0), n(4)?.max(0.0));
                self.shape(&Shape::ellipse(n(1)?, n(2)?, rx, ry, detail));
            }
            "line" => {
                let mut line = Shape::default();
                line.move_to((n(1)?, n(2)?));
                line.line_to((n(3)?, n(4)?));
                self.pen(&line);
            }
            "path" => {
                let shape = path(v, detail)?;
                self.shape(&shape);
            }
            "font" => {
                if !matches!(*v.get(1)?, "sans" | "serif" | "mono") {
                    return None;
                }
                self.now.bold = v.get(2) == Some(&"bold");
                self.now.mono = v.get(1) == Some(&"mono");
            }
            "text" => self.text(&v[4.min(v.len())..].join(" "), n(1)?, n(2)?, n(3)?),
            "textbox" => {
                let (x, y, width, px) = (n(1)?, n(2)?, n(3)?, n(4)?);
                if px <= 0.0 {
                    return None;
                }
                for (i, line) in self.lines(&v[5..], width, px).iter().enumerate() {
                    self.text(line, x, y + i as f64 * px * 1.3, px);
                }
            }
            "material" => {
                self.material = Some(match *v.get(1)? {
                    "honey" => Material::Honey,
                    "metal" => Material::Metal,
                    _ => return None,
                });
            }
            // The simpler word for the same look, for hosts without materials.
            "effect" => match *v.get(1)? {
                "goo" => {
                    self.material.get_or_insert(Material::Metal);
                }
                "none" => self.material = None,
                _ => return None,
            },
            // `size` is read before; the rest is not known here.
            _ => return None,
        }
        Some(())
    }

    fn blend(&mut self, way: Way, stops: &[&str]) -> Option<()> {
        let gradient = Gradient::new(way, stops)?;
        self.gradient = Some(gradient.clone());
        self.fill = Fill::Blend(gradient);
        Some(())
    }

    fn turn(&mut self, by: Transform) {
        self.now.transform = self.now.transform.after(&by);
    }

    /// Fills and strokes a shape in the app's units.
    fn shape(&mut self, shape: &Shape) {
        if !matches!(self.fill, Fill::None) {
            let on_screen = shape.moved(&self.now.transform);
            let fill = self.fill.clone();
            self.paint_shape(&on_screen, &fill);
        }
        self.pen(shape);
    }

    fn pen(&mut self, shape: &Shape) {
        if let Some(ink) = self.stroke {
            let mut outline = shape.stroked(self.pen).moved(&self.now.transform);
            let t = &self.now.transform;
            if t.a * t.d - t.b * t.c < 0.0 {
                // A mirror turns every piece the other way round, but all alike.
                for line in &mut outline.lines {
                    line.points.reverse();
                }
            }
            self.paint_shape(&outline, &Fill::Plain(ink));
        }
    }

    fn paint_shape(&mut self, shape: &Shape, fill: &Fill) {
        let mask = Mask::of(shape, self.out.w, self.out.h, self.edge());
        self.paint(mask, fill);
    }

    /// How far outside the canvas a shape still matters: its shadow can reach in.
    fn edge(&self) -> i32 {
        self.now.shadow.map_or(0, |s| {
            let far = s.blur * 2.0 + s.dx.abs().max(s.dy.abs());
            far.min(4000.0) as i32 + 1
        })
    }

    fn paint(&mut self, mask: Mask, fill: &Fill) {
        if let Some(s) = self.now.shadow
            && !self.now.erase
        {
            // A browser's blur of `b` is a Gaussian of half that.
            let grow = s.blur as i32 * 2;
            let mut dark = Mask::empty(
                mask.x - grow,
                mask.y - grow,
                mask.w + 2 * grow,
                mask.h + 2 * grow,
            );
            for y in 0..mask.h {
                let from = (y * mask.w) as usize;
                let to = ((y + grow) * dark.w + grow) as usize;
                let row = &mask.cover[from..from + mask.w as usize];
                dark.cover[to..to + row.len()].copy_from_slice(row);
            }
            dark.blur(s.blur / 2.0);
            dark.x += floor(s.dx + 0.5) as i32;
            dark.y += floor(s.dy + 0.5) as i32;
            self.put(&dark, &Fill::Plain(s.ink));
        }
        self.put(&mask, fill);
    }

    fn put(&mut self, mask: &Mask, fill: &Fill) {
        // A gradient lies in the app's units, whatever way they are turned.
        let back = match fill {
            Fill::Blend(_) => self.now.transform.inverse(),
            _ => None,
        };
        let alpha = (self.now.alpha * 256.0 + 0.5) as u32;
        let (x0, x1) = (mask.x.max(0), (mask.x + mask.w).min(self.out.w));
        for y in mask.y.max(0)..(mask.y + mask.h).min(self.out.h) {
            for x in x0..x1 {
                let mut cover = u32::from(mask.at(x, y));
                if let Some(clip) = &self.now.clip {
                    cover = cover * u32::from(clip.at(x, y)) / 255;
                }
                if cover == 0 {
                    continue;
                }
                let ink = match (fill, &back) {
                    (Fill::Plain(ink), _) => *ink,
                    (Fill::Blend(g), Some(back)) => {
                        let (x, y) = back.apply((f64::from(x) + 0.5, f64::from(y) + 0.5));
                        g.at(x, y)
                    }
                    _ => return,
                };
                let part = u32::from(ink[3]) * cover * alpha / 256;
                let at = (y * self.out.w + x) as usize;
                self.out.px[at] = over(self.out.px[at], ink, part, self.now.erase);
            }
        }
    }

    fn style(&self, px: f64) -> Style {
        Style {
            size: (px + 0.5).clamp(1.0, 2000.0) as u32,
            weight: if self.now.bold {
                ts::WEIGHT_BOLD
            } else {
                ts::WEIGHT_REGULAR
            },
            tracking: 0,
        }
    }

    fn lines(&self, words: &[&str], width: f64, px: f64) -> Vec<String> {
        // Measured large, so that rounding does not count.
        let style = self.style(px * 8.0);
        let mono = self.now.mono;
        let fits = |t: &str| f64::from(measure(t, &style, mono)) <= width * 8.0 * 256.0;
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in words {
            let longer = alloc::format!("{line} {word}");
            if !line.is_empty() && fits(&longer) {
                line = longer;
                continue;
            }
            if !line.is_empty() {
                lines.push(core::mem::take(&mut line));
            }
            for ch in word.chars() {
                line.push(ch);
                if line.chars().count() > 1 && !fits(&line) {
                    line.pop();
                    lines.push(core::mem::take(&mut line));
                    line.push(ch);
                }
            }
        }
        lines.push(line);
        lines.truncate(500);
        lines
    }

    /// Text with its left end at `x` and its baseline at `y`.
    fn text(&mut self, text: &str, x: f64, y: f64, px: f64) {
        let t = self.now.transform;
        let size = t.size();
        if text.is_empty() || matches!(self.fill, Fill::None) || px <= 0.0 || size <= 0.0 {
            return;
        }
        let style = self.style(px * size);
        let at = t.apply((x, y));
        let mono = self.now.mono;
        let long = measure(text, &style, mono) / FP + 1;
        let (up, down) = (style.size as i32 * 5 / 4, style.size as i32 / 2);
        let edge = self.edge() + 2;
        // Not turned or stretched: right on the screen's pixels, as sharp as it gets.
        let upright = t.b == 0.0 && t.c == 0.0 && (t.a - t.d).abs() < 1e-9 && t.a > 0.0;
        let mask = if upright {
            let (left, top) = (floor(at.0) as i32 - 2, floor(at.1) as i32 - up);
            let x0 = left.max(-edge);
            let y0 = top.max(-edge);
            let x1 = (left + long + 6).min(self.out.w + edge);
            let y1 = (top + up + down).min(self.out.h + edge);
            let x = ((at.0 - f64::from(x0)) * f64::from(FP)) as i32;
            let y = ((at.1 - f64::from(y0)) * f64::from(FP)) as i32;
            let room = Rect::new(x0, y0, x1 - x0, y1 - y0);
            written(text, &style, (x, y), room, mono)
        } else {
            let flat = Rect::new(0, 0, long + 6, up + down);
            let flat = written(text, &style, (2 * FP, up * FP), flat, mono);
            // Where each pixel comes from in the flat text.
            let place = t
                .after(&Transform::shift(x, y))
                .after(&Transform::scale(1.0 / size, 1.0 / size))
                .after(&Transform::shift(-2.0, -f64::from(up)));
            let Some(back) = place.inverse() else {
                return;
            };
            let frame = Shape::rect(0.0, 0.0, f64::from(flat.w), f64::from(flat.h));
            let mut mask = Mask::of(&frame.moved(&place), self.out.w, self.out.h, edge);
            for y in 0..mask.h {
                for x in 0..mask.w {
                    let here = (f64::from(x + mask.x) + 0.5, f64::from(y + mask.y) + 0.5);
                    let from = back.apply(here);
                    mask.cover[(y * mask.w + x) as usize] = between(&flat, from);
                }
            }
            mask
        };
        let fill = self.fill.clone();
        self.paint(mask, &fill);
    }
}

/// `text` as cover, with the pen starting at `pen` (1/256 px) inside `r`.
fn written(text: &str, style: &Style, pen: (i32, i32), r: Rect, mono: bool) -> Mask {
    let mut mask = Mask::empty(r.x, r.y, r.w, r.h);
    let mut px = vec![0u32; mask.cover.len()];
    if let Some(mut c) = Canvas::new(&mut px, mask.w as u32, mask.h as u32) {
        let white = zelqa_design::Color::rgb(255, 255, 255);
        if mono {
            let face = TextFace::new(Family::Mono, false).stack();
            c.text_with(&face, text, pen.0, pen.1, style, white);
        } else {
            c.text(text, pen.0, pen.1, style, white);
        }
    }
    for (out, px) in mask.cover.iter_mut().zip(px) {
        *out = px as u8;
    }
    mask
}

/// How long `text` is, in 1/256 pixels.
fn measure(text: &str, style: &Style, mono: bool) -> i32 {
    if mono {
        TextFace::new(Family::Mono, false)
            .stack()
            .measure(text, style)
    } else {
        system_fonts().measure(text, style)
    }
}

/// The cover at a point between pixels.
fn between(mask: &Mask, (x, y): (f64, f64)) -> u8 {
    let (x, y) = (x - 0.5, y - 0.5);
    let (left, top) = (floor(x), floor(y));
    let (fx, fy) = (x - left, y - top);
    let at = |dx, dy| f64::from(mask.at(left as i32 + dx, top as i32 + dy));
    let row = |dy| at(0, dy) * (1.0 - fx) + at(1, dy) * fx;
    (row(0) * (1.0 - fy) + row(1) * fy + 0.5) as u8
}

/// Leaves of `mask` only what `other` covers too.
fn keep(mask: &mut Mask, other: &Mask) {
    for y in 0..mask.h {
        for x in 0..mask.w {
            let both = u32::from(other.at(x + mask.x, y + mask.y));
            let cover = &mut mask.cover[(y * mask.w + x) as usize];
            *cover = (u32::from(*cover) * both / 255) as u8;
        }
    }
}

/// `ink` over a pixel, with `part` of 255 times 255. Erasing takes away instead.
fn over(px: u32, ink: Ink, part: u32, erase: bool) -> u32 {
    let full = 255 * 255;
    let rest = full - part;
    let mix = |shift: u32, new: u32| {
        let new = if erase { 0 } else { new * part };
        let old = (px >> shift & 255) * rest;
        ((new + old + full / 2) / full) << shift
    };
    let [r, g, b, _] = ink.map(u32::from);
    mix(24, 255) | mix(16, r) | mix(8, g) | mix(0, b)
}

fn path(v: &[&str], detail: f64) -> Option<Shape> {
    let mut shape = Shape::default();
    let mut i = 1;
    let point = |i: &mut usize| {
        let p = (number(v, *i)?, number(v, *i + 1)?);
        *i += 2;
        Some(p)
    };
    while i < v.len() {
        let command = v[i];
        i += 1;
        match command {
            "M" => shape.move_to(point(&mut i)?),
            "L" => shape.line_to(point(&mut i)?),
            "Q" => {
                let pull = [point(&mut i)?];
                shape.curve_to(&pull, point(&mut i)?, detail);
            }
            "C" => {
                let pull = [point(&mut i)?, point(&mut i)?];
                shape.curve_to(&pull, point(&mut i)?, detail);
            }
            "Z" => shape.close(),
            _ => return None,
        }
    }
    Some(shape)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(p: &Picture, x: i32, y: i32) -> [i32; 4] {
        let v = p.px[(y * p.w + x) as usize];
        let a = (v >> 24) as i32;
        let straight = |shift: u32| match a {
            0 => 0,
            _ => ((v >> shift & 255) as i32 * 255 + a / 2) / a,
        };
        [straight(16), straight(8), straight(0), a]
    }

    /// The owner's own cases for this drawing language, from the Varde repository.
    #[test]
    fn the_contract_test_vectors_hold() {
        for case in include_str!("../testdata/lerret.txt")
            .split("\n=== ")
            .skip(1)
        {
            let (name, rest) = case.split_once('\n').unwrap();
            let (commands, checks) = rest.split_once("\n---\n").unwrap();
            for k in [1, 2] {
                let picture = draw(commands, k);
                for line in checks.lines().filter(|l| !l.is_empty()) {
                    let n: Vec<i32> = line
                        .split_whitespace()
                        .map(|w| w.parse().unwrap())
                        .collect();
                    if n.len() == 2 {
                        assert_eq!((picture.w, picture.h), (n[0] * k, n[1] * k), "{name}");
                        continue;
                    }
                    let got = at(&picture, n[0] * k, n[1] * k);
                    for c in 0..4 {
                        assert!(
                            (got[c] - n[c + 2]).abs() <= n[6],
                            "{name} at {}x: ({}, {}) is {got:?}, not {:?}",
                            k,
                            n[0],
                            n[1],
                            &n[2..6]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn text_is_drawn_and_turned() {
        let ink = |p: &Picture, r: (i32, i32, i32, i32)| {
            let inside = |i: usize| {
                let (x, y) = (i as i32 % p.w, i as i32 / p.w);
                x >= r.0 && y >= r.1 && x < r.2 && y < r.3
            };
            let all = p.px.iter().enumerate();
            all.filter(|(i, v)| inside(*i) && **v >> 24 > 100).count()
        };
        let flat = draw("size 200 200; text 20 40 20 Hallo", 1);
        assert!(ink(&flat, (18, 20, 90, 48)) > 100);
        assert_eq!(ink(&flat, (0, 60, 200, 200)), 0);
        // A quarter turn: the same word runs down from the same point.
        let down = draw(
            "size 200 200; translate 20 40; rotate 90; text 0 0 20 Hallo",
            1,
        );
        assert!(ink(&down, (12, 38, 48, 110)) > 100);
        assert_eq!(ink(&down, (60, 0, 200, 200)), 0);
        let (a, b) = (ink(&flat, (0, 0, 200, 200)), ink(&down, (0, 0, 200, 200)));
        assert!(a.abs_diff(b) < a / 5, "{a} and {b}");
    }

    #[test]
    fn a_text_box_breaks_its_lines() {
        let one = draw("size 300 200; textbox 10 30 280 16 ett to tre fire fem", 1);
        let more = draw("size 300 200; textbox 10 30 60 16 ett to tre fire fem", 1);
        let lowest = |p: &Picture| p.px.iter().rposition(|v| *v != 0).unwrap() as i32 / p.w;
        assert!(lowest(&one) < 40);
        assert!(lowest(&more) > 50);
        let right = |p: &Picture| {
            let on = p.px.iter().enumerate().filter(|(_, v)| **v != 0);
            on.map(|(i, _)| i as i32 % p.w).max().unwrap()
        };
        assert!(right(&more) <= 72, "{}", right(&more));
    }

    #[test]
    fn nothing_an_app_writes_can_stop_the_drawing() {
        let words = [
            "size",
            "fill",
            "stroke",
            "rect",
            "circle",
            "path",
            "M",
            "Q",
            "C",
            "Z",
            "L",
            "text",
            "textbox",
            "clip",
            "save",
            "restore",
            "rotate",
            "scale",
            "translate",
            "lingrad",
            "radgrad",
            "congrad",
            "shadow",
            "erase",
            "alpha",
            "grad",
            "#f00",
            "#12345678",
            "#æøå",
            "0",
            "-3",
            "1e300",
            "-1e9",
            "NaN",
            "inf",
            "40",
            "2.5",
            "1e-300",
            ";",
            "\n",
            "blåbær",
        ];
        let mut seed = 7u64;
        for _ in 0..400 {
            let mut text = String::from("size 60 40;");
            for _ in 0..60 {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(99);
                text.push_str(words[(seed >> 33) as usize % words.len()]);
                text.push(' ');
            }
            // No assertion: it must come back, whatever it drew.
            let _ = draw(&text.replace("size", "alpha"), 1);
        }
    }

    use alloc::format;

    fn channels(p: &Picture, x: i32, y: i32) -> (u32, u32, u32, u32) {
        let v = p.px[(y * p.w + x) as usize];
        (v >> 24, (v >> 16) & 255, (v >> 8) & 255, v & 255)
    }

    #[test]
    fn honey_is_gold_and_metal_is_grey() {
        let draw_of = |what: &str| {
            draw(
                &format!("size 120 120; fill #3080ff; circle 60 60 40; material {what}"),
                1,
            )
        };
        let honey = draw_of("honey");
        let (a, r, g, b) = channels(&honey, 60, 60);
        assert!(a > 180 && r > g && g > b && r > 90, "{a} {r} {g} {b}");
        assert_eq!(channels(&honey, 2, 2).0, 0, "the corner is bare");
        let metal = draw_of("metal");
        let (a, r, g, b) = channels(&metal, 60, 60);
        assert!(a == 255 && r.abs_diff(b) < 70 && b >= r, "{a} {r} {g} {b}");
        // The shadow falls below the drop, not above it.
        let below = channels(&metal, 66, 106).0;
        let above = channels(&metal, 54, 14).0;
        assert!(below > above + 20, "{below} {above}");
        // A surface that is lit has places of more than one colour.
        let mut seen = std::collections::BTreeSet::new();
        for y in 30..90 {
            seen.insert(metal.px[(y * 120 + 60) as usize]);
        }
        assert!(seen.len() > 20, "{}", seen.len());
    }

    #[test]
    fn shapes_near_each_other_run_together() {
        let two = "size 160 80; fill #000000; circle 50 40 28; circle 111 40 28";
        let plain = draw(two, 1);
        assert_eq!(channels(&plain, 80, 40).0, 0, "there is a gap");
        let liquid = draw(&format!("{two}; material honey"), 1);
        assert!(
            channels(&liquid, 80, 40).0 > 150,
            "{:?}",
            channels(&liquid, 80, 40)
        );
    }

    #[test]
    fn a_word_that_is_not_a_material_changes_nothing() {
        let one = "size 60 60; fill #ff0000; rect 10 10 40 40";
        let plain = draw(one, 1);
        assert_eq!(draw(&format!("{one}; material jam"), 1), plain);
        assert_eq!(draw(&format!("{one}; material"), 1), plain);
        assert_ne!(draw(&format!("{one}; effect goo"), 1), plain);
        assert_eq!(draw(&format!("{one}; effect goo; effect none"), 1), plain);
        // Nothing drawn is nothing made.
        assert_eq!(draw("size 60 60; material honey", 1), draw("size 60 60", 1));
    }
}
