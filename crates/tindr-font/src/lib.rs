// SPDX-License-Identifier: Apache-2.0
//! Tindr Sans, Tindr's own typeface, and its rasteriser.
//!
//! Glyphs are centre lines of strokes (designed in `design/font/tindr-sans.glyphs`, flattened
//! to line segments at build time). Drawing computes, for every pixel centre, the signed
//! distance to the stroked shape and turns it into coverage (anti-aliasing over one pixel).
//! Only integer arithmetic is used, so the result is bit-identical on the host, in the x86-64
//! kernel (no FPU use) and in the AArch64 kernel, which is what lets golden images match exactly.
//! One design scales to any pixel size and stroke weight.
#![no_std]

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod glyphs_parser;
#[cfg(test)]
mod tests;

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

/// Fixed-point scale for positions: 1/256 pixel.
pub const FP: i32 = 256;
const END_ROUND: u8 = 0;
const END_BUTT: u8 = 1;
const MAX_SEGMENTS: usize = 256;

impl Glyph {
    pub fn segments(&self) -> &'static [Seg] {
        &SEGMENTS[self.first..self.first + self.count]
    }
}

/// The glyph for `c`, or the replacement glyph (U+FFFD) if Tindr Sans does not have it.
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
    /// Stroke weight in thousandths of the size.
    pub weight: u32,
    /// Extra advance per glyph in thousandths of the size (may be negative).
    pub tracking: i32,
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
fn isqrt(v: i64) -> i64 {
    if v <= 0 { 0 } else { (v as u64).isqrt() as i64 }
}

/// Draws `c` with its origin at (`x`, `baseline`) in 1/256 px. `plot(x, y, coverage)` is
/// called once for every pixel with coverage > 0 (coverage 1..=255).
pub fn draw_glyph(
    c: char,
    x: i32,
    baseline: i32,
    style: &Style,
    plot: &mut impl FnMut(i32, i32, u8),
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
    plot: &mut impl FnMut(i32, i32, u8),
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
