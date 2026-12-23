// SPDX-License-Identifier: Apache-2.0
//! Software drawing for ZELQA (the seed of the M10 graphics library).
//!
//! Everything draws into a [`Canvas`] of `0x00RRGGBB` pixels; [`present`] converts to the
//! framebuffer's pixel format. All arithmetic is integer, so the same scene gives the same
//! pixels on the host, on x86-64 and on AArch64 (host golden images equal QEMU captures).
#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;
pub mod compositor;
pub mod hidpi;
pub mod log_lines;
pub mod logo;
pub mod scenes;
pub mod showcase;
#[cfg(test)]
mod tests;
pub mod vector;

pub use compositor::{Compositor, DamageTracker, Layer, Vsync};
pub use hidpi::Scale;
mod sprite;
pub use sprite::sprite;
#[cfg(test)]
mod hidpi_tests;
pub use vector::{blur_scratch_len, shadow_scratch_len};
pub use zelqa_design::Color;
pub use zelqa_font::{FP, Family, FontStack, Style, TextFace, Typeface, system_fonts};

/// Framebuffer pixel layouts (32 bits per pixel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Byte order R, G, B, x in memory (`0x00BBGGRR` as a little-endian u32).
    Rgbx,
    /// Byte order B, G, R, x in memory (`0x00RRGGBB` as a little-endian u32).
    Bgrx,
    /// Arbitrary contiguous channel masks.
    Masks { r: u32, g: u32, b: u32 },
}

fn pack_mask(v: u8, mask: u32) -> u32 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let bits = (mask >> shift).count_ones().min(8);
    ((u32::from(v) >> (8 - bits)) << shift) & mask
}

impl Format {
    /// Encodes an `0x00RRGGBB` pixel.
    pub fn encode(self, rgb: u32) -> u32 {
        let (r, g, b) = ((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        match self {
            Format::Bgrx => rgb & 0x00FF_FFFF,
            Format::Rgbx => u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16),
            Format::Masks {
                r: mr,
                g: mg,
                b: mb,
            } => pack_mask(r, mr) | pack_mask(g, mg) | pack_mask(b, mb),
        }
    }
}

pub const fn rgb(c: Color) -> u32 {
    ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32
}

/// Mixes `fg` over `bg` with coverage `a` (0..=255), in sRGB space, rounded.
pub fn mix(bg: u32, fg: u32, a: u8) -> u32 {
    let a = u32::from(a);
    let ch = |s: u32| {
        let (b, f) = ((bg >> s) & 0xFF, (fg >> s) & 0xFF);
        ((f * a + b * (255 - a) + 127) / 255) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// Integer square root (floor).
pub fn isqrt(v: i64) -> i64 {
    if v <= 0 { 0 } else { (v as u64).isqrt() as i64 }
}

/// Distance from (`px`, `py`) to the segment (`ax`, `ay`)–(`bx`, `by`).
fn dist_to_seg(px: i64, py: i64, ax: i64, ay: i64, bx: i64, by: i64) -> i64 {
    let (dx, dy) = (bx - ax, by - ay);
    let (rx, ry) = (px - ax, py - ay);
    let len2 = dx * dx + dy * dy;
    if len2 == 0 {
        return isqrt(rx * rx + ry * ry);
    }
    let t = (rx * dx + ry * dy).clamp(0, len2);
    let (qx, qy) = (dx * t / len2, dy * t / len2);
    let (ex, ey) = (rx - qx, ry - qy);
    isqrt(ex * ex + ey * ey)
}

/// Non-zero winding of `pts` about (`x`, `y`), both in 1/256 px.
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

/// Winding and distance to the nearest edge, from a point in 1/256 px.
fn wind_and_dist(pts: &[(i32, i32)], x: i64, y: i64) -> (i32, i64) {
    let mut best = i64::MAX;
    let n = pts.len();
    for i in 0..n {
        let (ax, ay) = (i64::from(pts[i].0), i64::from(pts[i].1));
        let (bx, by) = (i64::from(pts[(i + 1) % n].0), i64::from(pts[(i + 1) % n].1));
        best = best.min(dist_to_seg(x, y, ax, ay, bx, by));
    }
    (winding(pts, x, y), best)
}

/// Sub-pixel grid for polygon coverage (8×8 = 64 steps).
const POLY_AA: i64 = 8;

/// A rectangle in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }
}

/// 4x4 ordered-dither thresholds (0..16), so gradients have no visible bands.
const BAYER: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// A drawing surface of `0x00RRGGBB` pixels, `width * height` row-major.
pub struct Canvas<'a> {
    px: &'a mut [u32],
    width: i32,
    height: i32,
    /// Left, top, right and bottom of what may be drawn on.
    limits: (i32, i32, i32, i32),
}

impl core::fmt::Debug for Canvas<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Canvas({}x{})", self.width, self.height)
    }
}

impl<'a> Canvas<'a> {
    /// `None` if the buffer is smaller than `width * height` or a dimension is not positive.
    pub fn new(px: &'a mut [u32], width: u32, height: u32) -> Option<Self> {
        let (w, h) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
        if w <= 0 || h <= 0 || px.len() < (width as usize).checked_mul(height as usize)? {
            return None;
        }
        Some(Canvas {
            px,
            width: w,
            height: h,
            limits: (0, 0, w, h),
        })
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn pixels(&self) -> &[u32] {
        &self.px[..(self.width * self.height) as usize]
    }

    pub fn get(&self, x: i32, y: i32) -> Option<u32> {
        let on = x >= 0 && y >= 0 && x < self.width && y < self.height;
        on.then(|| self.px[(y * self.width + x) as usize])
    }

    /// Runs `draw` so that nothing it draws lands outside `r`. Only [`Self::fill`] and
    /// [`Self::copy_from`], which replace the whole canvas, still do.
    pub fn within<R>(&mut self, r: Rect, draw: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.limits;
        let (x0, y0, x1, y1) = self.clip(r);
        self.limits = (x0, y0, x1.max(x0), y1.max(y0));
        let out = draw(self);
        self.limits = before;
        out
    }

    /// Where the pixel is, if it may be drawn on.
    pub(crate) fn index(&self, x: i32, y: i32) -> Option<usize> {
        let (x0, y0, x1, y1) = self.limits;
        (x >= x0 && y >= y0 && x < x1 && y < y1).then(|| (y * self.width + x) as usize)
    }

    /// Blends `color` into pixel (x, y) with coverage `a`; outside pixels are ignored.
    pub fn blend(&mut self, x: i32, y: i32, color: Color, a: u8) {
        if let Some(i) = self.index(x, y) {
            self.px[i] = match a {
                0 => return,
                255 => rgb(color),
                _ => mix(self.px[i], rgb(color), a),
            };
        }
    }

    fn clip(&self, r: Rect) -> (i32, i32, i32, i32) {
        (
            r.x.max(self.limits.0),
            r.y.max(self.limits.1),
            r.x.saturating_add(r.w).min(self.limits.2),
            r.y.saturating_add(r.h).min(self.limits.3),
        )
    }

    /// Replaces the whole canvas with `pixels` (same size, XRGB); ignored if
    /// the length differs.
    pub fn copy_from(&mut self, pixels: &[u32]) {
        if pixels.len() == self.px.len() {
            self.px.copy_from_slice(pixels);
        }
    }

    /// Replaces the pixels of `r` with those at the same place in `pixels`, a picture of
    /// the canvas's size; ignored if the length differs.
    pub fn copy_part(&mut self, pixels: &[u32], r: Rect) {
        let (x0, y0, x1, y1) = self.clip(r);
        if pixels.len() != self.px.len() || x0 >= x1 {
            return;
        }
        for y in y0..y1 {
            let row = (y * self.width) as usize;
            let part = row + x0 as usize..row + x1 as usize;
            self.px[part.clone()].copy_from_slice(&pixels[part]);
        }
    }

    /// Replaces the pixels of `r` with `pixels`, row by row; what is outside the canvas is
    /// left out, and nothing happens when the length is wrong.
    pub fn put(&mut self, r: Rect, pixels: &[u32]) {
        if r.w <= 0 || r.h <= 0 || pixels.len() != r.w as usize * r.h as usize {
            return;
        }
        let (x0, y0, x1, y1) = self.clip(r);
        if x0 >= x1 {
            return;
        }
        for y in y0..y1 {
            let from = (y - r.y) as usize * r.w as usize + (x0 - r.x) as usize;
            let to = (y * self.width + x0) as usize;
            let n = (x1 - x0) as usize;
            self.px[to..to + n].copy_from_slice(&pixels[from..from + n]);
        }
    }

    pub fn fill(&mut self, color: Color) {
        let c = rgb(color);
        let n = (self.width * self.height) as usize;
        self.px[..n].fill(c);
    }

    pub fn fill_rect(&mut self, r: Rect, color: Color) {
        let (x0, y0, x1, y1) = self.clip(r);
        if x0 >= x1 {
            return; // Nothing of it is on the canvas.
        }
        let c = rgb(color);
        for y in y0..y1 {
            let row = (y * self.width) as usize;
            self.px[row + x0 as usize..row + x1 as usize].fill(c);
        }
    }

    /// Vertical gradient from `top` (first row of `r`) to `bottom` (last row), ordered dither.
    pub fn vertical_gradient(&mut self, r: Rect, top: Color, bottom: Color) {
        let (x0, y0, x1, y1) = self.clip(r);
        let span = (r.h - 1).max(1) as u32;
        for y in y0..y1 {
            let t = (y - r.y) as u32;
            // Channel value in 1/16 steps; the dither threshold picks the rounding direction.
            let ch = |a: u8, b: u8| (u32::from(a) * (span - t) + u32::from(b) * t) * 16 / span;
            let (r16, g16, b16) = (
                ch(top.r, bottom.r),
                ch(top.g, bottom.g),
                ch(top.b, bottom.b),
            );
            for x in x0..x1 {
                let d = BAYER[(y & 3) as usize][(x & 3) as usize];
                let q = |v: u32| ((v + d) / 16).min(255);
                self.px[(y * self.width + x) as usize] = (q(r16) << 16) | (q(g16) << 8) | q(b16);
            }
        }
    }

    /// Filled rectangle with anti-aliased round corners of radius `radius` pixels.
    pub fn fill_round_rect(&mut self, r: Rect, radius: i32, color: Color, alpha: u8) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let radius = radius.clamp(0, r.w.min(r.h) / 2);
        let (x0, y0, x1, y1) = self.clip(r);
        let fp = i64::from(FP);
        let rad = i64::from(radius) * fp;
        if radius == 0 && x0 < x1 {
            // No corners: blend whole rows (the same pixels, much faster).
            let src = rgb(color);
            let a = alpha;
            for y in y0..y1 {
                let base = y as usize * self.width as usize;
                let row = &mut self.px[base + x0 as usize..base + x1 as usize];
                match a {
                    0 => return,
                    255 => row.fill(src),
                    _ => row.iter_mut().for_each(|p| *p = mix(*p, src, a)),
                }
            }
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                // Distance from the pixel centre to the nearest corner centre, if in a corner.
                let cx = i64::from(x) * fp + fp / 2;
                let cy = i64::from(y) * fp + fp / 2;
                let left = i64::from(r.x) * fp + rad;
                let right = i64::from(r.x + r.w) * fp - rad;
                let top = i64::from(r.y) * fp + rad;
                let bottom = i64::from(r.y + r.h) * fp - rad;
                let dx = if cx < left {
                    left - cx
                } else if cx > right {
                    cx - right
                } else {
                    0
                };
                let dy = if cy < top {
                    top - cy
                } else if cy > bottom {
                    cy - bottom
                } else {
                    0
                };
                let cov = if dx > 0 && dy > 0 {
                    (fp / 2 - (isqrt(dx * dx + dy * dy) - rad)).clamp(0, fp)
                } else {
                    fp
                };
                let a = (cov * i64::from(alpha) / fp) as u8;
                self.blend(x, y, color, a);
            }
        }
    }

    /// Fills everything below the polyline `pts` (x sorted ascending, 1/256 px) down to the
    /// bottom of the canvas, anti-aliased along the line.
    pub fn fill_below(&mut self, pts: &[(i32, i32)], color: Color, alpha: u8) {
        let fp = i64::from(FP);
        for x in 0..self.width {
            let cx = i64::from(x) * fp + fp / 2;
            let Some(w) = pts
                .windows(2)
                .find(|w| i64::from(w[0].0) <= cx && cx <= i64::from(w[1].0) && w[0].0 < w[1].0)
            else {
                continue;
            };
            let (ax, ay, bx, by) = (
                i64::from(w[0].0),
                i64::from(w[0].1),
                i64::from(w[1].0),
                i64::from(w[1].1),
            );
            let (dx, dy) = (bx - ax, by - ay);
            let line_y = ay + dy * (cx - ax) / dx;
            let len = isqrt(dx * dx + dy * dy).max(1);
            let top = ((line_y - fp) / fp).max(0) as i32;
            for y in top..self.height {
                let cy = i64::from(y) * fp + fp / 2;
                // Signed distance below the line, perpendicular to it.
                let d = (cy - line_y) * dx / len;
                let cov = (fp / 2 + d).clamp(0, fp);
                if cov == fp {
                    let c = rgb(color);
                    for yy in y..self.height {
                        let Some(i) = self.index(x, yy) else {
                            continue;
                        };
                        self.px[i] = if alpha == 255 {
                            c
                        } else {
                            mix(self.px[i], c, alpha)
                        };
                    }
                    break;
                }
                self.blend(x, y, color, (cov * i64::from(alpha) / fp) as u8);
            }
        }
    }

    /// Strokes the polyline `pts` (1/256 px) with round ends and joins, `width` in 1/256 px.
    pub fn stroke(&mut self, pts: &[(i32, i32)], width: i32, color: Color, alpha: u8) {
        if pts.len() < 2 {
            return;
        }
        let fp = i64::from(FP);
        let r = i64::from(width.max(1)) / 2;
        let pad = r + fp;
        let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for &(x, y) in pts {
            x0 = x0.min(i64::from(x) - pad);
            y0 = y0.min(i64::from(y) - pad);
            x1 = x1.max(i64::from(x) + pad);
            y1 = y1.max(i64::from(y) + pad);
        }
        let (cw, ch) = (i64::from(self.width), i64::from(self.height));
        let clamp_x = |v: i64| v.div_euclid(fp).clamp(0, cw - 1);
        let clamp_y = |v: i64| v.div_euclid(fp).clamp(0, ch - 1);
        for py in clamp_y(y0)..=clamp_y(y1) {
            for px in clamp_x(x0)..=clamp_x(x1) {
                let (cx, cy) = (px * fp + fp / 2, py * fp + fp / 2);
                let mut best = i64::MAX;
                for w in pts.windows(2) {
                    let (ax, ay) = (i64::from(w[0].0), i64::from(w[0].1));
                    let (dx, dy) = (i64::from(w[1].0) - ax, i64::from(w[1].1) - ay);
                    let len2 = dx * dx + dy * dy;
                    let (rx, ry) = (cx - ax, cy - ay);
                    let t = if len2 == 0 {
                        0
                    } else {
                        (rx * dx + ry * dy).clamp(0, len2)
                    };
                    let (qx, qy) = if len2 == 0 {
                        (0, 0)
                    } else {
                        (dx * t / len2, dy * t / len2)
                    };
                    let (ex, ey) = (rx - qx, ry - qy);
                    best = best.min(isqrt(ex * ex + ey * ey));
                }
                let cov = (fp / 2 - (best - r)).clamp(0, fp);
                self.blend(
                    px as i32,
                    py as i32,
                    color,
                    (cov * i64::from(alpha) / fp) as u8,
                );
            }
        }
    }

    /// Fills the polygon `pts` (1/256 px, last edge closes to the first), anti-aliased
    /// with 8×8 integer coverage along the edges. Fewer than three vertices is a
    /// no-op. Uses a non-zero winding rule.
    pub fn fill_polygon(&mut self, pts: &[(i32, i32)], color: Color, alpha: u8) {
        if pts.len() < 3 || alpha == 0 {
            return;
        }
        let fp = i64::from(FP);
        let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for &(x, y) in pts {
            x0 = x0.min(i64::from(x));
            y0 = y0.min(i64::from(y));
            x1 = x1.max(i64::from(x));
            y1 = y1.max(i64::from(y));
        }
        // Expand by one pixel so the AA fringe is not clipped.
        x0 -= fp;
        y0 -= fp;
        x1 += fp;
        y1 += fp;
        let (cw, ch) = (i64::from(self.width), i64::from(self.height));
        let clamp_x = |v: i64| v.div_euclid(fp).clamp(0, cw - 1);
        let clamp_y = |v: i64| v.div_euclid(fp).clamp(0, ch - 1);
        let px0 = clamp_x(x0);
        let px1 = clamp_x(x1);
        let py0 = clamp_y(y0);
        let py1 = clamp_y(y1);
        let samples = POLY_AA * POLY_AA;
        for py in py0..=py1 {
            for px in px0..=px1 {
                let (cx, cy) = (px * fp + fp / 2, py * fp + fp / 2);
                let (wind, best) = wind_and_dist(pts, cx, cy);
                // Further than one pixel from every edge: the whole pixel is uniform.
                if best >= fp {
                    if wind != 0 {
                        self.blend(px as i32, py as i32, color, alpha);
                    }
                    continue;
                }
                let mut inside = 0i64;
                for sy in 0..POLY_AA {
                    let sy_c = py * fp + (sy * 2 + 1) * fp / (2 * POLY_AA);
                    for sx in 0..POLY_AA {
                        let sx_c = px * fp + (sx * 2 + 1) * fp / (2 * POLY_AA);
                        if winding(pts, sx_c, sy_c) != 0 {
                            inside += 1;
                        }
                    }
                }
                if inside > 0 {
                    let a = (inside * i64::from(alpha) + samples / 2) / samples;
                    self.blend(px as i32, py as i32, color, a as u8);
                }
            }
        }
    }

    /// Draws `text` with its left end at `x` and baseline at `baseline` (1/256 px).
    /// Returns the pen position after the text.
    ///
    /// Uses [`system_fonts`]. Prefer [`Self::text_with`] when a primary font plus
    /// fallback chain should be selected explicitly.
    pub fn text(&mut self, text: &str, x: i32, baseline: i32, style: &Style, color: Color) -> i32 {
        self.text_with(&system_fonts(), text, x, baseline, style, color)
    }

    /// Like [`Self::text`], but drawn with `fonts` (a typeface or a [`FontStack`]).
    pub fn text_with(
        &mut self,
        fonts: &impl Typeface,
        text: &str,
        x: i32,
        baseline: i32,
        style: &Style,
        color: Color,
    ) -> i32 {
        fonts.draw_text(text, x, baseline, style, &mut |px, py, a| {
            self.blend(px, py, color, a)
        })
    }

    /// Draws `text` centred horizontally on `centre_x` (1/256 px), snapped to whole pixels.
    pub fn text_centred(
        &mut self,
        text: &str,
        centre_x: i32,
        baseline: i32,
        style: &Style,
        color: Color,
    ) {
        self.text_centred_with(&system_fonts(), text, centre_x, baseline, style, color);
    }

    /// Like [`Self::text_centred`], but drawn with `fonts`.
    pub fn text_centred_with(
        &mut self,
        fonts: &impl Typeface,
        text: &str,
        centre_x: i32,
        baseline: i32,
        style: &Style,
        color: Color,
    ) {
        let w = fonts.measure(text, style);
        let x = (centre_x - w / 2) / FP * FP;
        self.text_with(fonts, text, x, baseline, style, color);
    }

    /// Draws `text` word-wrapped to `max_width` (1/256 px), lines `line_height` apart.
    /// Returns the baseline below the last line.
    #[allow(clippy::too_many_arguments)]
    pub fn text_wrapped(
        &mut self,
        text: &str,
        x: i32,
        baseline: i32,
        max_width: i32,
        line_height: i32,
        style: &Style,
        color: Color,
    ) -> i32 {
        self.text_wrapped_with(
            &system_fonts(),
            text,
            x,
            baseline,
            max_width,
            line_height,
            style,
            color,
        )
    }

    /// Like [`Self::text_wrapped`], but drawn with `fonts`.
    #[allow(clippy::too_many_arguments)]
    pub fn text_wrapped_with(
        &mut self,
        fonts: &impl Typeface,
        text: &str,
        x: i32,
        baseline: i32,
        max_width: i32,
        line_height: i32,
        style: &Style,
        color: Color,
    ) -> i32 {
        let mut y = baseline;
        for paragraph in text.split('\n') {
            // Greedy wrapping: the current line is paragraph[start..end].
            let mut line: Option<(usize, usize)> = None;
            for word in paragraph.split(' ').filter(|w| !w.is_empty()) {
                let ws = word.as_ptr() as usize - paragraph.as_ptr() as usize;
                let we = ws + word.len();
                line = match line {
                    None => Some((ws, we)),
                    Some((ls, _)) if fonts.measure(&paragraph[ls..we], style) <= max_width => {
                        Some((ls, we))
                    }
                    Some((ls, le)) => {
                        self.text_with(fonts, &paragraph[ls..le], x, y, style, color);
                        y += line_height;
                        Some((ws, we))
                    }
                };
            }
            if let Some((ls, le)) = line {
                self.text_with(fonts, &paragraph[ls..le], x, y, style, color);
            }
            y += line_height;
        }
        y
    }
}

/// Copies only `regions` of `canvas` to a framebuffer with `stride` pixels per row,
/// converting each pixel to `format`. Each rectangle is clipped to the canvas and
/// to `fb_width` x `fb_height`; malformed or out-of-range rows are skipped.
pub fn present_regions(
    canvas: &Canvas<'_>,
    fb: &mut [u32],
    fb_width: u32,
    fb_height: u32,
    stride: u32,
    format: Format,
    regions: &[Rect],
) {
    let max_w = i32::try_from(fb_width).unwrap_or(i32::MAX);
    let max_h = i32::try_from(fb_height).unwrap_or(i32::MAX);
    let stride = stride as usize;
    for &r in regions {
        if r.w <= 0 || r.h <= 0 {
            continue;
        }
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = r.x.saturating_add(r.w).min(canvas.width).min(max_w);
        let y1 = r.y.saturating_add(r.h).min(canvas.height).min(max_h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let (x0, x1) = (x0 as usize, x1 as usize);
        for y in y0..y1 {
            let src = (y as usize) * canvas.width as usize;
            let dst = (y as usize) * stride;
            let Some(row) = fb.get_mut(dst + x0..dst + x1) else {
                continue;
            };
            for (i, &px) in canvas.px[src + x0..src + x1].iter().enumerate() {
                row[i] = format.encode(px);
            }
        }
    }
}

/// Copies `canvas` to a framebuffer with `stride` pixels per row, converting to `format`.
/// `fb` must hold at least `stride * (height - 1) + width` pixels; extra canvas area is clipped.
pub fn present(
    canvas: &Canvas<'_>,
    fb: &mut [u32],
    fb_width: u32,
    fb_height: u32,
    stride: u32,
    format: Format,
) {
    let w = (canvas.width as u32).min(fb_width) as usize;
    let h = (canvas.height as u32).min(fb_height) as usize;
    for y in 0..h {
        let src = &canvas.px[y * canvas.width as usize..][..w];
        let Some(dst) = fb.get_mut(y * stride as usize..y * stride as usize + w) else {
            return;
        };
        for (d, &s) in dst.iter_mut().zip(src) {
            *d = format.encode(s);
        }
    }
}

/// Integer UI scale for a screen: 1 up to 2000 px wide (a 1920x1080 monitor is one to
/// one), 2 up to 3200, then 3.
pub fn scale_for(width: u32, height: u32) -> u32 {
    let short = width.min(height * 16 / 10);
    match short {
        0..=2000 => 1,
        2001..=3200 => 2,
        _ => 3,
    }
}
