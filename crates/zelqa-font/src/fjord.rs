// SPDX-License-Identifier: Apache-2.0
//! Fjord Sans: three typographic weights rasterised with 8×8 integer coverage.

use crate::{FP, Style, Typeface, WEIGHT_BOLD, WEIGHT_THIN, typographic_weight};
use alloc::vec;
use alloc::vec::Vec;

/// One cmap glyph: advance in font units and a range of contours in [`CONTOURS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FjordGlyph {
    pub ch: char,
    pub advance: u16,
    pub first_contour: u16,
    pub contour_count: u16,
}

/// One closed contour: `count` (x, y) pairs packed in [`XY`] starting at `first`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FjordContour {
    pub first: u32,
    pub count: u16,
}

include!(concat!(env!("OUT_DIR"), "/fjord.rs"));

/// Fjord Sans, the primary system face. Missing glyphs fall back to ZELQA Sans
/// through [`crate::system_fonts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FjordSans;

/// The Fjord Sans typeface (all three weights; the cut is selected by [`Style::weight`]).
pub static FJORD_SANS: FjordSans = FjordSans;

#[derive(Clone, Copy)]
struct Face {
    glyphs: &'static [FjordGlyph],
    contours: &'static [FjordContour],
    xy: &'static [i16],
    kerns: &'static [(u32, i16)],
}

macro_rules! face {
    ($module:path) => {{
        use $module as m;
        Face {
            glyphs: m::GLYPHS,
            contours: m::CONTOURS,
            xy: m::XY,
            kerns: m::KERNS,
        }
    }};
}

fn face(weight: u32) -> Face {
    match typographic_weight(weight) {
        WEIGHT_THIN => face!(thin),
        WEIGHT_BOLD => face!(bold),
        _ => face!(regular),
    }
}

/// Source Serif 4, for long texts.
mod serif {
    use super::{FjordContour, FjordGlyph};
    include!(concat!(env!("OUT_DIR"), "/serif.rs"));
}

/// JetBrains Mono, where every letter is as wide as the next.
mod mono {
    use super::{FjordContour, FjordGlyph};
    include!(concat!(env!("OUT_DIR"), "/mono.rs"));
}

/// Inter, for the text of the apps' windows.
mod inter {
    use super::{FjordContour, FjordGlyph};
    include!(concat!(env!("OUT_DIR"), "/inter.rs"));
}

// The families share one set of sums for turning font units into pixels.
const _: () = assert!(serif::UNITS == UNITS && mono::UNITS == UNITS && inter::UNITS == UNITS);

/// The kinds of letters every program can ask for by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Family {
    /// Without serifs: Fjord Sans, the face of the system.
    #[default]
    Sans,
    /// With serifs, for long texts: Source Serif 4.
    Serif,
    /// Every letter equally wide, for code and terminals: JetBrains Mono.
    Mono,
    /// The text in the windows of apps: Inter. What is bold there is only half so.
    Ui,
    /// The same, where bold is as bold as pages on the web mean it.
    Heavy,
}

/// A family, upright or italic, as a typeface. The weight comes from [`Style::weight`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextFace {
    pub family: Family,
    pub italic: bool,
}

impl TextFace {
    pub const fn new(family: Family, italic: bool) -> Self {
        TextFace { family, italic }
    }

    /// The outlines for `weight`, and how far to lean them, in thousandths of the height:
    /// italics that have not been drawn are slanted instead.
    fn outlines(self, weight: u32) -> (Face, i32) {
        const LEAN: i32 = 200;
        let bold = typographic_weight(weight) == WEIGHT_BOLD;
        let lean = if self.italic { LEAN } else { 0 };
        match (self.family, bold, self.italic) {
            (Family::Sans, ..) => (face(weight), lean),
            (Family::Serif, false, true) => (face!(serif::italic), 0),
            (Family::Serif, true, _) => (face!(serif::bold), lean),
            (Family::Serif, false, false) => (face!(serif::regular), 0),
            (Family::Mono, true, _) => (face!(mono::bold), lean),
            (Family::Mono, false, _) => (face!(mono::regular), lean),
            (Family::Ui, true, _) => (face!(inter::bold), lean),
            (Family::Heavy, true, _) => (face!(inter::heavy), lean),
            (Family::Ui | Family::Heavy, false, _) => (face!(inter::regular), lean),
        }
    }

    /// This face with the others behind it, for letters it does not have.
    pub fn stack(self) -> crate::FontStack<'static> {
        macro_rules! behind {
            ($family:ident, $italic:literal, $other:ident) => {{
                const FIRST: &TextFace = &TextFace::new(Family::$family, $italic);
                const REST: &[&dyn Typeface] = &[
                    &TextFace::new(Family::$other, $italic),
                    &crate::symbols::SYMBOLS,
                    &crate::ZELQA_SANS,
                ];
                crate::FontStack::new(FIRST, REST)
            }};
        }
        // Behind the fixed-width letters everything is held to their width, or the
        // columns of a table would shift at every sign they do not have.
        macro_rules! celled {
            ($italic:literal) => {{
                const FIRST: &TextFace = &TextFace::new(Family::Mono, $italic);
                const REST: &[&dyn Typeface] = &[&Cell(&[
                    &crate::symbols::CELL_SYMBOLS,
                    &TextFace::new(Family::Sans, $italic),
                    &crate::symbols::SYMBOLS,
                    &crate::ZELQA_SANS,
                ])];
                crate::FontStack::new(FIRST, REST)
            }};
        }
        match (self.family, self.italic) {
            (Family::Sans, false) => crate::system_fonts(),
            (Family::Sans, true) => behind!(Sans, true, Serif),
            (Family::Serif, false) => behind!(Serif, false, Sans),
            (Family::Serif, true) => behind!(Serif, true, Sans),
            (Family::Mono, false) => celled!(false),
            (Family::Mono, true) => celled!(true),
            (Family::Ui, false) => behind!(Ui, false, Sans),
            (Family::Ui, true) => behind!(Ui, true, Sans),
            (Family::Heavy, false) => behind!(Heavy, false, Sans),
            (Family::Heavy, true) => behind!(Heavy, true, Sans),
        }
    }
}

/// The width of every fixed-width letter, in font units.
const CELL: i32 = 600;

/// The height a sign that is shrunk to fit a cell is shrunk about.
const MIDDLE: i32 = 330;

/// Faces whose signs are each given one cell: centred in it, and made smaller where
/// they are wider.
struct Cell(&'static [&'static dyn Typeface]);

impl Cell {
    fn face(&self, c: char) -> Option<&'static dyn Typeface> {
        let has = self.0.iter().find(|f| f.has_glyph(c));
        has.or_else(|| self.0.last()).copied()
    }
}

impl Typeface for Cell {
    fn has_glyph(&self, c: char) -> bool {
        self.0.iter().any(|f| f.has_glyph(c))
    }

    fn advance(&self, _c: char, style: &Style) -> i32 {
        to_fp(CELL, style.size)
            + (i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000) as i32
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let Some(face) = self.face(c) else {
            return;
        };
        let cell = to_fp(CELL, style.size);
        let own = face.advance(
            c,
            &Style {
                tracking: 0,
                ..*style
            },
        );
        if own <= cell {
            face.draw_glyph(c, x + (cell - own) / 2, baseline, style, plot);
            return;
        }
        let size = (i64::from(style.size) * i64::from(cell) / i64::from(own)) as u32;
        let smaller = Style { size, ..*style };
        let lift = to_fp(MIDDLE, style.size) - to_fp(MIDDLE, size);
        let spare = cell
            - face.advance(
                c,
                &Style {
                    tracking: 0,
                    ..smaller
                },
            );
        face.draw_glyph(c, x + spare / 2, baseline - lift, &smaller, plot);
    }
}

fn lookup(glyphs: &'static [FjordGlyph], c: char) -> Option<&'static FjordGlyph> {
    glyphs
        .binary_search_by_key(&c, |g| g.ch)
        .ok()
        .map(|i| &glyphs[i])
}

fn to_fp(units: i32, size: u32) -> i32 {
    (i64::from(units) * i64::from(size) * i64::from(FP) / i64::from(UNITS)) as i32
}

fn kern_units(kerns: &[(u32, i16)], left: char, right: char) -> i16 {
    let key = (left as u32) << 16 | (right as u32);
    kerns
        .binary_search_by_key(&key, |k| k.0)
        .ok()
        .map(|i| kerns[i].1)
        .unwrap_or(0)
}

/// Sub-pixel grid for polygon coverage (8×8 = 64 steps), same as the logo path.
const POLY_AA: i64 = 8;

/// Fills the contours with the non-zero rule, from 8×8 samples in each pixel. Each row
/// of samples is cut into spans where it crosses an edge, so the work follows the
/// outline and not the area.
pub fn fill_contours(contours: &[&[(i32, i32)]], plot: &mut dyn FnMut(i32, i32, u8)) {
    let fp = i64::from(FP);
    let step = fp / POLY_AA;
    let points = || contours.iter().filter(|c| c.len() >= 3).copied().flatten();
    let (Some(x0), Some(x1)) = (points().map(|p| p.0).min(), points().map(|p| p.0).max()) else {
        return;
    };
    let (Some(y0), Some(y1)) = (points().map(|p| p.1).min(), points().map(|p| p.1).max()) else {
        return;
    };
    let (px0, px1) = (i64::from(x0).div_euclid(fp), i64::from(x1).div_euclid(fp));
    let (py0, py1) = (i64::from(y0).div_euclid(fp), i64::from(y1).div_euclid(fp));
    let width = (px1 - px0 + 1) as usize;
    let mut inside = vec![0u32; width];
    let mut crossings: Vec<(i64, i32)> = Vec::new();
    for py in py0..=py1 {
        inside.fill(0);
        for sub in 0..POLY_AA {
            let y = py * fp + sub * step + step / 2;
            crossings.clear();
            for pts in contours.iter().filter(|c| c.len() >= 3) {
                let mut a = pts[pts.len() - 1];
                for &b in *pts {
                    let (ax, ay) = (i64::from(a.0), i64::from(a.1));
                    let (bx, by) = (i64::from(b.0), i64::from(b.1));
                    a = b;
                    let turn = i32::from(ay <= y && by > y) - i32::from(by <= y && ay > y);
                    if turn != 0 {
                        crossings.push((ax + (y - ay) * (bx - ax) / (by - ay), turn));
                    }
                }
            }
            crossings.sort_unstable_by_key(|c| c.0);
            let mut wind = 0i32;
            for pair in crossings.windows(2) {
                wind += pair[0].1;
                if wind == 0 {
                    continue;
                }
                // Samples from the first crossing up to the second, counted from `px0`.
                let first = |x: i64| (x - px0 * fp - step / 2 + step - 1).div_euclid(step).max(0);
                let (mut at, end) = (first(pair[0].0), first(pair[1].0));
                while at < end {
                    let pixel = at / POLY_AA;
                    let next = ((pixel + 1) * POLY_AA).min(end);
                    if let Some(count) = inside.get_mut(pixel as usize) {
                        *count += (next - at) as u32;
                    }
                    at = next;
                }
            }
        }
        let samples = (POLY_AA * POLY_AA) as u32;
        for (column, &count) in inside.iter().enumerate() {
            let cover = ((count * 255 + samples / 2) / samples) as u8;
            if cover > 0 {
                plot((px0 + column as i64) as i32, py as i32, cover);
            }
        }
    }
}

impl Typeface for TextFace {
    fn has_glyph(&self, c: char) -> bool {
        // Left to the faces behind, though this one may draw them too.
        // The fixed-width face keeps its own, the four plain arrows among them, but
        // for the filled circle, which would not match the empty one.
        let theirs = c != '\u{25cf}';
        if crate::drawn_alike(c) && (self.family != Family::Mono || !theirs) {
            return false;
        }
        lookup(self.outlines(crate::WEIGHT_REGULAR).0.glyphs, c).is_some()
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        let adv =
            lookup(self.outlines(style.weight).0.glyphs, c).map_or(0, |g| i32::from(g.advance));
        to_fp(adv, style.size)
            + (i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000) as i32
    }

    fn kern(&self, left: char, right: char, style: &Style) -> i32 {
        let kerns = self.outlines(style.weight).0.kerns;
        to_fp(i32::from(kern_units(kerns, left, right)), style.size)
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let (face, lean) = self.outlines(style.weight);
        let Some(g) = lookup(face.glyphs, c) else {
            return;
        };
        let first = g.first_contour as usize;
        let last = first + g.contour_count as usize;
        let shapes: Vec<Vec<(i32, i32)>> = face.contours[first..last]
            .iter()
            .map(|contour| {
                let start = contour.first as usize;
                face.xy[start..start + 2 * contour.count as usize]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[px, py]| {
                        let (px, py) = (i32::from(px), i32::from(py));
                        let px = px + py * lean / 1000;
                        (x + to_fp(px, style.size), baseline - to_fp(py, style.size))
                    })
                    .collect()
            })
            .collect();
        let refs: Vec<&[(i32, i32)]> = shapes.iter().map(Vec::as_slice).collect();
        fill_contours(&refs, plot);
    }
}

/// Fjord Sans is the upright sans face.
const SANS: TextFace = TextFace::new(Family::Sans, false);

impl Typeface for FjordSans {
    fn has_glyph(&self, c: char) -> bool {
        SANS.has_glyph(c)
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        SANS.advance(c, style)
    }

    fn kern(&self, left: char, right: char, style: &Style) -> i32 {
        SANS.kern(left, right, style)
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        SANS.draw_glyph(c, x, baseline, style, plot);
    }
}

/// The slow way to fill, sample by sample: what [`fill_contours`] must equal.
#[cfg(test)]
mod reference {
    use super::{FP, POLY_AA};
    use alloc::vec::Vec;

    fn winding(pts: &[(i32, i32)], x: i64, y: i64) -> i32 {
        let mut wind = 0i32;
        let n = pts.len();
        for i in 0..n {
            let (ax, ay) = (i64::from(pts[i].0), i64::from(pts[i].1));
            let (bx, by) = (i64::from(pts[(i + 1) % n].0), i64::from(pts[(i + 1) % n].1));
            if ay == by {
                continue;
            }
            let upward = ay <= y && by > y;
            let downward = by <= y && ay > y;
            if !(upward || downward) {
                continue;
            }
            let xint = ax + (y - ay) * (bx - ax) / (by - ay);
            if xint > x {
                wind += if upward { 1 } else { -1 };
            }
        }
        wind
    }

    fn dist_to_seg(px: i64, py: i64, ax: i64, ay: i64, bx: i64, by: i64) -> i64 {
        let (dx, dy) = (bx - ax, by - ay);
        let (rx, ry) = (px - ax, py - ay);
        let len2 = dx * dx + dy * dy;
        if len2 == 0 {
            return crate::isqrt(rx * rx + ry * ry);
        }
        let t = (rx * dx + ry * dy).clamp(0, len2);
        let (qx, qy) = (dx * t / len2, dy * t / len2);
        let (ex, ey) = (rx - qx, ry - qy);
        crate::isqrt(ex * ex + ey * ey)
    }

    fn winding_all(contours: &[&[(i32, i32)]], x: i64, y: i64) -> i32 {
        let mut wind = 0i32;
        for pts in contours {
            if pts.len() >= 3 {
                wind += winding(pts, x, y);
            }
        }
        wind
    }

    fn min_edge_dist(contours: &[&[(i32, i32)]], x: i64, y: i64) -> i64 {
        let mut best = i64::MAX;
        for pts in contours {
            let n = pts.len();
            if n < 2 {
                continue;
            }
            for i in 0..n {
                let (ax, ay) = (i64::from(pts[i].0), i64::from(pts[i].1));
                let (bx, by) = (i64::from(pts[(i + 1) % n].0), i64::from(pts[(i + 1) % n].1));
                best = best.min(dist_to_seg(x, y, ax, ay, bx, by));
            }
        }
        best
    }

    pub fn fill_contours(contours: &[&[(i32, i32)]], plot: &mut dyn FnMut(i32, i32, u8)) {
        if contours.iter().all(|c| c.len() < 3) {
            return;
        }
        let fp = i64::from(FP);
        let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for pts in contours {
            for &(x, y) in *pts {
                x0 = x0.min(i64::from(x));
                y0 = y0.min(i64::from(y));
                x1 = x1.max(i64::from(x));
                y1 = y1.max(i64::from(y));
            }
        }
        if x0 > x1 {
            return;
        }
        x0 -= fp;
        y0 -= fp;
        x1 += fp;
        y1 += fp;
        let px0 = x0.div_euclid(fp);
        let px1 = x1.div_euclid(fp);
        let py0 = y0.div_euclid(fp);
        let py1 = y1.div_euclid(fp);
        let samples = POLY_AA * POLY_AA;
        for py in py0..=py1 {
            for px in px0..=px1 {
                let (cx, cy) = (px * fp + fp / 2, py * fp + fp / 2);
                let best = min_edge_dist(contours, cx, cy);
                let cover = if best >= fp {
                    if winding_all(contours, cx, cy) != 0 {
                        255
                    } else {
                        0
                    }
                } else {
                    let mut inside = 0i64;
                    for sy in 0..POLY_AA {
                        let sy_c = py * fp + (sy * 2 + 1) * fp / (2 * POLY_AA);
                        for sx in 0..POLY_AA {
                            let sx_c = px * fp + (sx * 2 + 1) * fp / (2 * POLY_AA);
                            if winding_all(contours, sx_c, sy_c) != 0 {
                                inside += 1;
                            }
                        }
                    }
                    ((inside * 255 + samples / 2) / samples) as u8
                };
                if cover > 0 {
                    plot(px as i32, py as i32, cover);
                }
            }
        }
    }

    #[test]
    fn spans_equal_samples() {
        let mut seed = 99u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 12) % n
        };
        for round in 0..400 {
            let contours: Vec<Vec<(i32, i32)>> = (0..1 + next(3))
                .map(|_| {
                    (0..3 + next(9))
                        .map(|_| (next(6000) as i32 - 1500, next(6000) as i32 - 1500))
                        .collect()
                })
                .collect();
            let refs: Vec<&[(i32, i32)]> = contours.iter().map(Vec::as_slice).collect();
            let (mut fast, mut slow) = (Vec::new(), Vec::new());
            super::fill_contours(&refs, &mut |x, y, a| fast.push((x, y, a)));
            fill_contours(&refs, &mut |x, y, a| slow.push((x, y, a)));
            assert_eq!(fast, slow, "round {round}");
        }
    }
}
