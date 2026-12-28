// SPDX-License-Identifier: Apache-2.0
//! What scripts draw on: the pixels of a `<canvas>`, and the ways to fill them (HTML,
//! 4.12.5 «The canvas element», and Compositing 1).

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use zelqa_draw::{Fill, Ink as Paint, Matrix, Outline, Pen, Sheet, Step, Stop, cover};

use super::finish::{Mix, Own};
use super::letters::Fonts;
use super::look::{Look, Window};
use super::pictures::Pix;
use super::sheet::{Decl, Sheets};
use super::value::{Ink, floor, round};

/// The most pixels of one canvas, and the most of its cuts that are kept.
pub const MOST_PIXELS: i64 = 16 * 1024 * 1024;
const MOST_CUTS: usize = 64;

/// What something is filled with.
#[derive(Debug, Clone)]
pub enum Brush {
    Paint(Paint),
    /// A picture over and over: across, down, and the way back to its own pixels.
    Tiles(Rc<Pix>, [bool; 2], Matrix),
    /// Round a point, from so much of a turn past straight up.
    Round((f32, f32), f32, Vec<Stop>, Matrix),
}

impl Brush {
    fn at(&self, x: f32, y: f32) -> [u8; 4] {
        match self {
            Brush::Paint(paint) => paint.at(x, y),
            Brush::Tiles(pix, over, back) => {
                let (x, y) = back.at((x, y));
                let (mut x, mut y) = (floor(x), floor(y));
                if over[0] {
                    x = x.rem_euclid(pix.w);
                }
                if over[1] {
                    y = y.rem_euclid(pix.h);
                }
                if x < 0 || y < 0 || x >= pix.w || y >= pix.h {
                    return [0; 4];
                }
                apart(pix.px[(y * pix.w + x) as usize])
            }
            Brush::Round(at, from, stops, back) => {
                let (x, y) = back.at((x, y));
                let turn = crate::render::turned_to(x - at.0, y - at.1) as f32 / 65_536.0;
                // Counted from straight to the right.
                let turn = turn - 0.25 - from;
                zelqa_draw::between(stops, turn - floor(turn) as f32)
            }
        }
    }
}

/// Red, green, blue and cover of a pixel whose colours are multiplied by the last.
fn apart(px: u32) -> [u8; 4] {
    let a = px >> 24;
    if a == 0 {
        return [0; 4];
    }
    let part = |n: u32| ((px >> n & 255) * 255 / a).min(255) as u8;
    [part(16), part(8), part(0), a as u8]
}

/// How what is drawn goes together with what is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Over,
    Under,
    In,
    Out,
    Atop,
    UnderIn,
    UnderOut,
    UnderAtop,
    Lighter,
    Copy,
    Xor,
    Mix(Mix),
}

impl How {
    pub fn read(text: &str) -> Option<How> {
        Some(match text {
            "source-over" => How::Over,
            "destination-over" => How::Under,
            "source-in" => How::In,
            "source-out" => How::Out,
            "source-atop" => How::Atop,
            "destination-in" => How::UnderIn,
            "destination-out" => How::UnderOut,
            "destination-atop" => How::UnderAtop,
            "lighter" => How::Lighter,
            "copy" => How::Copy,
            "xor" => How::Xor,
            other => How::Mix(Mix::read(other).filter(|_| other != "normal")?),
        })
    }

    /// Whether it also changes what nothing is drawn on.
    fn reaches_all(self) -> bool {
        matches!(
            self,
            How::In | How::Out | How::UnderIn | How::UnderAtop | How::Copy
        )
    }

    /// `own` with what is `under` it, colours multiplied by their cover.
    fn of(self, under: u32, own: u32) -> u32 {
        let (a, b) = (own >> 24, under >> 24);
        let (keep, stay) = match self {
            How::Over => (255, 255 - a),
            How::Under => (255 - b, 255),
            How::In => (b, 0),
            How::Out => (255 - b, 0),
            How::Atop => (b, 255 - a),
            How::UnderIn => (0, a),
            How::UnderOut => (0, 255 - a),
            How::UnderAtop => (255 - b, a),
            How::Lighter => (255, 255),
            How::Copy => (255, 0),
            How::Xor => (255 - b, 255 - a),
            How::Mix(mix) => {
                if a == 0 {
                    return under;
                }
                // Mixed as far as there is something under it.
                let ([r, g, bl, _], [ur, ug, ub, _]) = (apart(own), apart(under));
                let one = mix.of([ur, ug, ub], [r, g, bl]);
                let part = |v: u8, w: u8| {
                    (u32::from(v) * b + u32::from(w) * (255 - b) + 127) / 255 * a / 255
                };
                let own = a << 24 | part(one[0], r) << 16 | part(one[1], g) << 8 | part(one[2], bl);
                return How::Over.of(under, own);
            }
        };
        let mut out = 0;
        for n in [0, 8, 16, 24] {
            let v = ((own >> n & 255) * keep + (under >> n & 255) * stay + 127) / 255;
            out |= v.min(255) << n;
        }
        out
    }
}

/// How something is drawn, besides what it is.
#[derive(Debug, Clone)]
pub struct Manner {
    pub how: How,
    /// How much of it is seen, from 0 to 1.
    pub seen: f32,
    /// How far off its shadow is, how soft, and its colour.
    pub shade: Option<((f32, f32), f32, Ink)>,
    /// Which cut holds, by the number [`Board::cut`] gave.
    pub cut: Option<usize>,
}

#[derive(Debug)]
pub struct Board {
    pub sheet: Sheet,
    cuts: Vec<Rc<[u8]>>,
    first: usize,
    /// It has been drawn on since it was last shown.
    pub fresh: bool,
}

/// The steps of a path from numbers: 0 moves, 1 is a line, 2 a curve and 3 closes.
pub fn path(numbers: &[f32]) -> Vec<(Vec<(f32, f32)>, bool)> {
    let mut steps = Vec::new();
    let mut at = 0;
    let get = |n: usize| {
        let v = numbers.get(n).copied().unwrap_or(0.0);
        if v.is_finite() {
            v.clamp(-1e6, 1e6)
        } else {
            0.0
        }
    };
    while let Some(kind) = numbers.get(at) {
        let spot = |n: usize| (get(at + 1 + 2 * n), get(at + 2 + 2 * n));
        match *kind as i32 {
            0 => {
                steps.push(Step::Move(spot(0)));
                at += 3;
            }
            1 => {
                steps.push(Step::Line(spot(0)));
                at += 3;
            }
            2 => {
                steps.push(Step::Curve(spot(0), spot(1), spot(2)));
                at += 7;
            }
            _ => {
                steps.push(Step::Close);
                at += 1;
            }
        }
    }
    Outline(steps).straight(Matrix::default(), 1.0)
}

/// Takes a place, its colour, and how much of it is covered.
type Plot<'a> = dyn FnMut(i32, i32, [u8; 4], f32) + 'a;

impl Board {
    pub fn new(w: i32, h: i32) -> Self {
        let (w, h) = (w.clamp(1, 8192), h.clamp(1, 8192));
        let h = (i64::from(h)).min(MOST_PIXELS / i64::from(w)).max(1) as i32;
        Board {
            sheet: Sheet::new(w, h),
            cuts: Vec::new(),
            first: 0,
            fresh: true,
        }
    }

    pub fn size(&self) -> (i32, i32) {
        (self.sheet.w, self.sheet.h)
    }

    /// As a picture a page can show.
    pub fn picture(&self) -> Pix {
        Pix {
            w: self.sheet.w,
            h: self.sheet.h,
            wide: self.sheet.w,
            px: self.sheet.px.clone(),
        }
    }

    fn mask(&self, cut: Option<usize>) -> Option<Rc<[u8]>> {
        let at = cut?.checked_sub(self.first)?;
        self.cuts.get(at).cloned()
    }

    /// Only what is in `lines` too is to be drawn on; gives the number of that cut.
    pub fn cut(&mut self, lines: &[Vec<(f32, f32)>], rule: Fill, within: Option<usize>) -> usize {
        let around = self.mask(within);
        let own = self.sheet.mask(lines, rule, around.as_deref());
        self.cuts.push(own.into());
        if self.cuts.len() > MOST_CUTS {
            self.cuts.remove(0);
            self.first += 1;
        }
        self.first + self.cuts.len() - 1
    }

    pub fn fill(&mut self, lines: &[Vec<(f32, f32)>], rule: Fill, brush: &Brush, as_: &Manner) {
        let size = self.size();
        self.draw(as_, &mut |plot| {
            cover(lines, rule, size, &mut |x, y, much| {
                plot(x, y, brush.at(x as f32 + 0.5, y as f32 + 0.5), much);
            });
        });
    }

    pub fn stroke(
        &mut self,
        lines: &[(Vec<(f32, f32)>, bool)],
        pen: &Pen,
        brush: &Brush,
        as_: &Manner,
    ) {
        let all = pen.along(lines, 1.0);
        self.fill(&all, Fill::Round, brush, as_);
    }

    /// Draws what `what` plots: a place, its colour, and how much of the pixel it covers.
    fn draw(&mut self, as_: &Manner, what: &mut dyn FnMut(&mut Plot<'_>)) {
        self.fresh = true;
        let (w, h) = self.size();
        let mask = self.mask(as_.cut);
        let lets = |at: usize| mask.as_ref().map_or(255, |m| u32::from(m[at]));
        let one = |ink: [u8; 4], much: f32| {
            let a = round(f32::from(ink[3]) * much * as_.seen).clamp(0, 255) as u32;
            let part = |v: u8| (u32::from(v) * a + 127) / 255;
            a << 24 | part(ink[0]) << 16 | part(ink[1]) << 8 | part(ink[2])
        };
        let times = |px: u32, by: u32| match by {
            255 => px,
            _ => [0, 8, 16, 24]
                .iter()
                .fold(0, |out, n| out | (((px >> n & 255) * by + 127) / 255) << n),
        };
        if as_.shade.is_none() && !as_.how.reaches_all() {
            let px = &mut self.sheet.px;
            what(&mut |x, y, ink, much| {
                if x < 0 || y < 0 || x >= w || y >= h {
                    return;
                }
                let at = (y * w + x) as usize;
                px[at] = as_.how.of(px[at], times(one(ink, much), lets(at)));
            });
            return;
        }
        // First by itself, and then laid over all of it.
        let mut own = vec![0u32; self.sheet.px.len()];
        what(&mut |x, y, ink, much| {
            if x >= 0 && y >= 0 && x < w && y < h {
                let at = (y * w + x) as usize;
                own[at] = How::Over.of(own[at], one(ink, much));
            }
        });
        let mut lay = |all: &[u32]| {
            for (at, (px, own)) in self.sheet.px.iter_mut().zip(all).enumerate() {
                let lets = lets(at);
                if lets > 0 && (*own != 0 || as_.how.reaches_all()) {
                    let new = as_.how.of(*px, *own);
                    *px = match lets {
                        255 => new,
                        _ => {
                            let mut out = 0;
                            for n in [0, 8, 16, 24] {
                                let (a, b) = (new >> n & 255, *px >> n & 255);
                                out |= ((a * lets + b * (255 - lets) + 127) / 255) << n;
                            }
                            out
                        }
                    };
                }
            }
        };
        if let Some((by, soft, ink)) = as_.shade {
            let mut shade = Own {
                w,
                h,
                px: vec![[0; 4]; own.len()],
            };
            let (dx, dy) = (round(by.0), round(by.1));
            for y in 0..h {
                for x in 0..w {
                    let (fx, fy) = (x - dx, y - dy);
                    if fx >= 0 && fy >= 0 && fx < w && fy < h {
                        let a = own[(fy * w + fx) as usize] >> 24;
                        let a = (a * u32::from(ink.a) + 127) / 255;
                        let part = |v: u8| ((u32::from(v) * a + 127) / 255) as u8;
                        let all = [part(ink.b), part(ink.g), part(ink.r), a as u8];
                        shade.px[(y * w + x) as usize] = all;
                    }
                }
            }
            shade.blur(round(soft / 2.0));
            let all: Vec<u32> = shade.px.into_iter().map(u32::from_le_bytes).collect();
            lay(&all);
        }
        lay(&own);
    }

    /// Draws a part of a picture, `by` leading from its pixels to those here.
    pub fn picture_on(
        &mut self,
        pix: &Pix,
        part: [f32; 4],
        by: Matrix,
        smooth: bool,
        as_: &Manner,
    ) {
        let [x0, y0, pw, ph] = part;
        let corners = [(x0, y0), (x0 + pw, y0), (x0 + pw, y0 + ph), (x0, y0 + ph)];
        let lines = vec![corners.iter().map(|c| by.at(*c)).collect::<Vec<_>>()];
        let Some(back) = by.undone() else {
            return;
        };
        // Made much smaller, each pixel is the mean of those it stands for.
        let less = back.size();
        let step = if smooth { floor(less).clamp(1, 16) } else { 1 };
        let (low, high) = ((x0, y0), (x0 + pw, y0 + ph));
        let get = |x: i32, y: i32| -> [i32; 4] {
            let x = x
                .clamp(floor(low.0), floor(high.0 - 0.001))
                .clamp(0, pix.w - 1);
            let y = y
                .clamp(floor(low.1), floor(high.1 - 0.001))
                .clamp(0, pix.h - 1);
            pix.px[(y * pix.w + x) as usize]
                .to_le_bytes()
                .map(i32::from)
        };
        let size = self.size();
        self.draw(as_, &mut |plot| {
            cover(&lines, Fill::Round, size, &mut |x, y, much| {
                let (fx, fy) = back.at((x as f32 + 0.5, y as f32 + 0.5));
                let mut sum = [0i32; 4];
                if !smooth {
                    sum = get(floor(fx), floor(fy));
                } else if step > 1 {
                    let (ix, iy) = (floor(fx) - step / 2, floor(fy) - step / 2);
                    for j in 0..step {
                        for i in 0..step {
                            let one = get(ix + i, iy + j);
                            for n in 0..4 {
                                sum[n] += one[n];
                            }
                        }
                    }
                    sum = sum.map(|v| v / (step * step));
                } else {
                    let (fx, fy) = (fx - 0.5, fy - 0.5);
                    let (ix, iy) = (floor(fx), floor(fy));
                    let px = round((fx - ix as f32) * 256.0);
                    let py = round((fy - iy as f32) * 256.0);
                    let four = [
                        get(ix, iy),
                        get(ix + 1, iy),
                        get(ix, iy + 1),
                        get(ix + 1, iy + 1),
                    ];
                    for n in 0..4 {
                        let top = four[0][n] * (256 - px) + four[1][n] * px;
                        let foot = four[2][n] * (256 - px) + four[3][n] * px;
                        sum[n] = (top * (256 - py) + foot * py + 32_768) >> 16;
                    }
                }
                let px = u32::from_le_bytes(sum.map(|v| v.clamp(0, 255) as u8));
                plot(x, y, apart(px), much);
            });
        });
    }

    /// Writes `text`, `by` leading from where its line is counted to here.
    pub fn write(&mut self, text: &str, look: &Rc<Look>, by: Matrix, brush: &Brush, as_: &Manner) {
        let size = self.size();
        self.draw(as_, &mut |plot| {
            super::drawing::letters_on(text, look, (0.0, 0.0), by, size, &mut |x, y, much| {
                plot(x, y, brush.at(x as f32 + 0.5, y as f32 + 0.5), much);
            });
        });
    }

    /// Red, green, blue and cover of all pixels of a part of it, a row at a time.
    pub fn read(&self, x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
        let mut out = Vec::with_capacity((w.max(0) * h.max(0) * 4) as usize);
        for j in y..y + h {
            for i in x..x + w {
                let inside = i >= 0 && j >= 0 && i < self.sheet.w && j < self.sheet.h;
                let px = match inside {
                    true => self.sheet.px[(j * self.sheet.w + i) as usize],
                    false => 0,
                };
                out.extend(apart(px));
            }
        }
        out
    }

    /// Puts pixels as they are, `wide` of them to a row, at a place.
    pub fn put(&mut self, all: &[u8], wide: i32, (x, y): (i32, i32), part: [i32; 4]) {
        self.fresh = true;
        let [px, py, pw, ph] = part;
        for j in py.max(0)..py + ph {
            for i in px.max(0)..(px + pw).min(wide) {
                let (to_x, to_y) = (x + i, y + j);
                if to_x < 0 || to_y < 0 || to_x >= self.sheet.w || to_y >= self.sheet.h {
                    continue;
                }
                let at = (j as usize * wide as usize + i as usize) * 4;
                let Some([r, g, b, a]) = all.get(at..at + 4) else {
                    return;
                };
                let a = u32::from(*a);
                let part = |v: u8| (u32::from(v) * a + 127) / 255;
                self.sheet.px[(to_y * self.sheet.w + to_x) as usize] =
                    a << 24 | part(*r) << 16 | part(*g) << 8 | part(*b);
            }
        }
    }
}

/// How words look that are written in `font`, as a sheet would say it; `None` where that
/// cannot be read.
pub fn letters(
    font: &str,
    spacing: f32,
    text: &str,
    fonts: &Rc<Fonts>,
    sheets: &Sheets,
) -> Rc<Look> {
    let decl = |name: &str, value: String| Decl {
        name: String::from(name),
        value,
        important: false,
    };
    let said = [
        decl("font", String::from(font)),
        decl("letter-spacing", alloc::format!("{spacing}px")),
    ];
    let window = Window {
        wide: 1000.0,
        high: 700.0,
        rem: 16.0,
        held: 1000.0,
    };
    let el = crate::html::Element {
        key: 0,
        tag: String::from("span"),
        attrs: Vec::new(),
        children: Vec::new(),
    };
    let mut first = Look::first();
    first.px = 10.0;
    let mut look = super::look::looked(&el, &first, &[], &said, &window);
    look.own = super::boxes::lettering(fonts, sheets, &look);
    super::boxes::lettered(fonts, text, &Rc::new(look))
}

/// How wide `text` is in letters that look like `look`.
pub fn wide(text: &str, look: &Look) -> f32 {
    super::boxes::wide(text, look) as f32 / zelqa_gfx::FP as f32
}
