// SPDX-License-Identifier: Apache-2.0
//! Fjord Sans (primary) and ZELQA Sans (fallback), plus their rasterisers.
//!
//! [`system_fonts`] is Fjord Sans with fallbacks for missing glyphs: the
//! signs that are shapes, ZELQA Sans (`#`, `&`, `@`, and so on) and then Inter. Fjord's CFF outlines are flattened at build time
//! and filled with 8×8 integer coverage; ZELQA Sans stays a stroke face whose
//! centre lines are flattened at build time. Only integer arithmetic is used, so
//! the result is bit-identical on the host, in the x86-64 kernel (no FPU use)
//! and in the AArch64 kernel, which is what lets golden images match exactly.
//!
//! Drawing goes through [`Typeface`] and [`FontStack`]. [`Style::weight`] is a
//! typographic weight class (Thin 100, Regular 400, Bold 700) that selects a
//! Fjord cut; the same class maps to a ZELQA Sans stroke width.
#![no_std]

extern crate alloc;

use alloc::string::String;
#[cfg(test)]
extern crate std;
#[cfg(test)]
mod glyphs_parser;
#[cfg(test)]
mod otf_parser;
#[cfg(test)]
mod tests;
pub mod truetype;
#[cfg(test)]
mod truetype_tests;

pub use truetype::{CacheStats, FontCache, FontError, GlyphBitmap, TrueTypeFace, TrueTypeFont};

/// A glyph: advance width in font units and its segments in [`SEGMENTS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    pub ch: char,
    pub advance: u16,
    pub first: usize,
    pub count: usize,
}

/// One stroke segment in quarter font units; `flags` hold the end styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seg {
    pub x0: i16,
    pub y0: i16,
    pub x1: i16,
    pub y1: i16,
    pub flags: u8,
}

include!(concat!(env!("OUT_DIR"), "/glyphs.rs"));

mod fjord;
mod symbols;
pub use fjord::{FJORD_SANS, Family, FjordSans, TextFace, fill_contours};

/// Fixed-point scale for positions: 1/256 pixel.
pub const FP: i32 = 256;

/// Typographic weight class (CSS-like). Thin is for large display sizes only;
/// Regular is the body default; Bold is for titles and the wordmark.
pub const WEIGHT_THIN: u32 = 100;
pub const WEIGHT_REGULAR: u32 = 400;
pub const WEIGHT_BOLD: u32 = 700;

/// Stroke width of the ZELQA Sans fallback, in thousandths of the em, one
/// value per typographic weight. Must match `design/tokens.toml`.
pub const STROKE_THIN: u32 = 56;
pub const STROKE_REGULAR: u32 = 78;
pub const STROKE_BOLD: u32 = 112;

/// Snaps `weight` to the nearest typographic class (100, 400 or 700).
pub const fn typographic_weight(weight: u32) -> u32 {
    if weight <= 250 {
        WEIGHT_THIN
    } else if weight >= 550 {
        WEIGHT_BOLD
    } else {
        WEIGHT_REGULAR
    }
}

/// ZELQA Sans stroke width in thousandths of the em for `weight`.
pub const fn stroke_for(weight: u32) -> u32 {
    match typographic_weight(weight) {
        WEIGHT_THIN => STROKE_THIN,
        WEIGHT_BOLD => STROKE_BOLD,
        _ => STROKE_REGULAR,
    }
}
const END_ROUND: u8 = 0;
const END_BUTT: u8 = 1;
const MAX_SEGMENTS: usize = 256;

impl Glyph {
    pub fn segments(&self) -> &'static [Seg] {
        &SEGMENTS[self.first..self.first + self.count]
    }
}

/// The glyph for `c`, or the replacement glyph (U+FFFD) if ZELQA Sans does not have it.
pub fn glyph(c: char) -> &'static Glyph {
    lookup(c).unwrap_or_else(|| lookup('\u{FFFD}').unwrap_or(&GLYPHS[0]))
}

/// The glyph for `c` if the typeface has one.
pub fn lookup(c: char) -> Option<&'static Glyph> {
    GLYPHS
        .binary_search_by_key(&c, |g| g.ch)
        .ok()
        .map(|i| &GLYPHS[i])
}

/// How to set a run of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// Em size in pixels.
    pub size: u32,
    /// Typographic weight class: Thin (100), Regular (400) or Bold (700).
    /// Selects a Fjord Sans cut, and a matching ZELQA Sans stroke width.
    pub weight: u32,
    /// Extra advance per glyph in thousandths of the size (may be negative).
    pub tracking: i32,
}

impl Style {
    /// The same style on a display with an integer HiDPI factor.
    ///
    /// Only the em size changes; weight and tracking are relative to the em.
    pub const fn scaled(self, factor: u32) -> Style {
        Style {
            size: self.size.saturating_mul(factor),
            weight: self.weight,
            tracking: self.tracking,
        }
    }
}

/// A typeface that can measure and draw glyphs.
///
/// Implement this for a new face and put it at the front of a [`FontStack`]
/// with ZELQA Sans as a fallback. The plot callback receives pixel coverage
/// (1..=255); faces may rasterise however they like, as long as they use
/// integer arithmetic so goldens stay bit-identical across architectures.
pub trait Typeface {
    /// Whether this face has a glyph for `c` (not counting a replacement glyph).
    fn has_glyph(&self, c: char) -> bool;

    /// Advance of `c` in 1/256 px, including tracking.
    fn advance(&self, c: char, style: &Style) -> i32;

    /// Draws `c` with its origin at (`x`, `baseline`) in 1/256 px.
    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    );

    /// Pair kerning in 1/256 px, applied between `left` and `right`. Zero if the
    /// face has no kern pair (or no kerning at all).
    fn kern(&self, _left: char, _right: char, _style: &Style) -> i32 {
        0
    }

    /// The text with the letters that are drawn as one put together, each such as a sign
    /// that only this face knows; nothing when there are none.
    fn joined(&self, _text: &str, _style: &Style) -> Option<String> {
        None
    }

    /// Width of `text` in 1/256 px (sum of advances and kerning, without the
    /// last glyph's tracking).
    fn measure(&self, text: &str, style: &Style) -> i32 {
        let tracking =
            (i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000) as i32;
        let mut total = 0i32;
        let mut prev = None;
        let joined = self.joined(text, style);
        for c in joined.as_deref().unwrap_or(text).chars() {
            if let Some(p) = prev {
                total += self.kern(p, c, style);
            }
            total += self.advance(c, style);
            prev = Some(c);
        }
        if text.is_empty() { 0 } else { total - tracking }
    }

    /// Draws `text` starting at (`x`, `baseline`) in 1/256 px; returns the pen afterwards.
    fn draw_text(
        &self,
        text: &str,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) -> i32 {
        let mut pen = x;
        let mut prev = None;
        let joined = self.joined(text, style);
        for c in joined.as_deref().unwrap_or(text).chars() {
            if let Some(p) = prev {
                pen += self.kern(p, c, style);
            }
            if c != ' ' {
                self.draw_glyph(c, pen, baseline, style, plot);
            }
            pen += self.advance(c, style);
            prev = Some(c);
        }
        pen
    }
}

/// ZELQA Sans, always available and the fallback of [`system_fonts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ZelqaSans;

/// The ZELQA Sans typeface.
pub static ZELQA_SANS: ZelqaSans = ZelqaSans;

impl Typeface for ZelqaSans {
    fn has_glyph(&self, c: char) -> bool {
        lookup(c).is_some()
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        advance(c, style)
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let mapped = Style {
            weight: stroke_for(style.weight),
            ..*style
        };
        draw_glyph(c, x, baseline, &mapped, plot);
    }
}

/// A primary typeface plus a fallback chain. A character is taken from the first
/// face that has it; if none do, the last fallback (or the primary, if the
/// chain is empty) draws its replacement glyph.
#[derive(Clone, Copy)]
pub struct FontStack<'a> {
    pub primary: &'a dyn Typeface,
    pub fallbacks: &'a [&'a dyn Typeface],
}

impl core::fmt::Debug for FontStack<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FontStack")
            .field("fallbacks", &self.fallbacks.len())
            .finish_non_exhaustive()
    }
}

impl<'a> FontStack<'a> {
    pub const fn new(primary: &'a dyn Typeface, fallbacks: &'a [&'a dyn Typeface]) -> Self {
        FontStack { primary, fallbacks }
    }

    /// The face that should draw `c`.
    pub fn face_for(&self, c: char) -> &'a dyn Typeface {
        if self.primary.has_glyph(c) {
            return self.primary;
        }
        for face in self.fallbacks {
            if face.has_glyph(c) {
                return *face;
            }
        }
        *self.fallbacks.last().unwrap_or(&self.primary)
    }
}

impl Typeface for FontStack<'_> {
    fn has_glyph(&self, c: char) -> bool {
        self.primary.has_glyph(c) || self.fallbacks.iter().any(|f| f.has_glyph(c))
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        self.face_for(c).advance(c, style)
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        self.face_for(c).draw_glyph(c, x, baseline, style, plot);
    }

    fn kern(&self, left: char, right: char, style: &Style) -> i32 {
        // Kern only within one face; a missing pair (including a fallback
        // glyph after a Fjord letter) is zero.
        self.face_for(left).kern(left, right, style)
    }
}

/// The signs ZELQA draws itself in every face but the fixed-width one, so that a
/// filled one and its empty twin match, and all arrows are of one family.
pub(crate) fn drawn_alike(c: char) -> bool {
    symbols::has(c)
        || matches!(
            c,
            '\u{2190}'..='\u{2199}' | '\u{21d0}' | '\u{21d2}' | '\u{21d4}' | '\u{21d5}'
        )
}

/// The fonts used to draw UI text: Fjord Sans, with the signs that are shapes, ZELQA Sans
/// and then Inter for glyphs the primary face does not have. Inter has the curly quotes and
/// currency signs that web pages are full of.
pub fn system_fonts() -> FontStack<'static> {
    const INTER: &fjord::TextFace = &fjord::TextFace::new(fjord::Family::Ui, false);
    // ZELQA Sans again at the end: the last face draws the box for what none has.
    const FALLBACKS: &[&dyn Typeface] = &[&symbols::SYMBOLS, &ZELQA_SANS, INTER, &ZELQA_SANS];
    FontStack::new(&FJORD_SANS, FALLBACKS)
}

/// Quarter font units to 1/256 px at `size`.
fn to_fp(quarter_units: i32, size: u32) -> i32 {
    (i64::from(quarter_units) * i64::from(size) * i64::from(FP) / (4 * UNITS as i64)) as i32
}

/// Advance of `c` in 1/256 px, including tracking.
pub fn advance(c: char, style: &Style) -> i32 {
    to_fp(i32::from(glyph(c).advance) * 4, style.size)
        + (i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000) as i32
}

/// Width of `text` in 1/256 px (sum of advances, without the last glyph's tracking).
pub fn measure(text: &str, style: &Style) -> i32 {
    let tracking =
        (i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000) as i32;
    let total: i32 = text.chars().map(|c| advance(c, style)).sum();
    if text.is_empty() { 0 } else { total - tracking }
}

/// A segment transformed to pixels (1/256 px), with precomputed length.
#[derive(Clone, Copy, Default)]
struct PxSeg {
    ax: i64,
    ay: i64,
    dx: i64,
    dy: i64,
    len: i64,
    start: u8,
    end: u8,
    min_x: i64,
    max_x: i64,
    min_y: i64,
    max_y: i64,
}

/// Signed distance (1/256 px) from pixel centre (px, py) to the stroke of half width `r`.
fn seg_sdf(s: &PxSeg, px: i64, py: i64, r: i64) -> i64 {
    let (rx, ry) = (px - s.ax, py - s.ay);
    if s.len == 0 {
        return isqrt(rx * rx + ry * ry) - r;
    }
    // Position along the segment (u) and distance from its line (v), both in 1/256 px.
    let u = (rx * s.dx + ry * s.dy) / s.len;
    let v = (rx * s.dy - ry * s.dx).abs() / s.len;
    let end_sdf = |over: i64, kind: u8| -> i64 {
        // `over` > 0: how far past this end the pixel is, along the segment.
        match kind {
            END_ROUND => isqrt(over * over + v * v) - r,
            END_BUTT => (v - r).max(over),
            _ => (v - r).max(over - r),
        }
    };
    if u < 0 {
        end_sdf(-u, s.start)
    } else if u > s.len {
        end_sdf(u - s.len, s.end)
    } else {
        v - r
    }
}

/// Integer square root (floor).
pub(crate) fn isqrt(v: i64) -> i64 {
    if v <= 0 { 0 } else { (v as u64).isqrt() as i64 }
}

/// Draws `c` with its origin at (`x`, `baseline`) in 1/256 px. `plot(x, y, coverage)` is
/// called once for every pixel with coverage > 0 (coverage 1..=255).
pub fn draw_glyph(
    c: char,
    x: i32,
    baseline: i32,
    style: &Style,
    plot: &mut (impl FnMut(i32, i32, u8) + ?Sized),
) {
    let g = glyph(c);
    let segs = g.segments();
    let mut px = [PxSeg::default(); MAX_SEGMENTS];
    let n = segs.len().min(MAX_SEGMENTS);
    // Half the stroke width, at least a quarter pixel so hairlines never vanish.
    let r = (i64::from(style.weight) * i64::from(style.size) * i64::from(FP) / 2000).max(64);
    let pad = r + i64::from(FP);
    let (mut gx0, mut gy0, mut gx1, mut gy1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for (d, s) in px.iter_mut().zip(segs) {
        let ax = i64::from(x) + i64::from(to_fp(i32::from(s.x0), style.size));
        let ay = i64::from(baseline) - i64::from(to_fp(i32::from(s.y0), style.size));
        let bx = i64::from(x) + i64::from(to_fp(i32::from(s.x1), style.size));
        let by = i64::from(baseline) - i64::from(to_fp(i32::from(s.y1), style.size));
        let (dx, dy) = (bx - ax, by - ay);
        // Square ends reach `r` beyond the point; round and butt ends stay within it.
        *d = PxSeg {
            ax,
            ay,
            dx,
            dy,
            len: isqrt(dx * dx + dy * dy),
            start: s.flags & 3,
            end: (s.flags >> 2) & 3,
            min_x: ax.min(bx) - pad - r,
            max_x: ax.max(bx) + pad + r,
            min_y: ay.min(by) - pad - r,
            max_y: ay.max(by) + pad + r,
        };
        gx0 = gx0.min(d.min_x);
        gy0 = gy0.min(d.min_y);
        gx1 = gx1.max(d.max_x);
        gy1 = gy1.max(d.max_y);
    }
    if n == 0 {
        return;
    }
    let fp = i64::from(FP);
    let (x0, x1) = (gx0.div_euclid(fp), gx1.div_euclid(fp));
    let (y0, y1) = (gy0.div_euclid(fp), gy1.div_euclid(fp));
    for py in y0..=y1 {
        let cy = py * fp + fp / 2;
        for pxl in x0..=x1 {
            let cx = pxl * fp + fp / 2;
            let mut best = i64::MAX;
            for s in &px[..n] {
                if cx < s.min_x || cx > s.max_x || cy < s.min_y || cy > s.max_y {
                    continue;
                }
                best = best.min(seg_sdf(s, cx, cy, r));
                if best <= -fp / 2 {
                    break;
                }
            }
            if best == i64::MAX {
                continue;
            }
            // Coverage falls from 1 to 0 as the distance goes from -0.5 px to +0.5 px.
            let cov = (fp / 2 - best).clamp(0, fp);
            if cov > 0 {
                plot(pxl as i32, py as i32, ((cov * 255) / fp) as u8);
            }
        }
    }
}

/// Draws `text` starting at (`x`, `baseline`) in 1/256 px; returns the pen position after it.
pub fn draw_text(
    text: &str,
    x: i32,
    baseline: i32,
    style: &Style,
    plot: &mut (impl FnMut(i32, i32, u8) + ?Sized),
) -> i32 {
    let mut pen = x;
    for c in text.chars() {
        if c != ' ' {
            draw_glyph(c, pen, baseline, style, plot);
        }
        pen += advance(c, style);
    }
    pen
}
