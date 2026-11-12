// SPDX-License-Identifier: Apache-2.0
//! Software drawing for Tindr (the seed of the M10 graphics library).
//!
//! Everything draws into a [`Canvas`] of `0x00RRGGBB` pixels; [`present`] converts to the
//! framebuffer's pixel format. All arithmetic is integer, so the same scene gives the same
//! pixels on the host, on x86-64 and on AArch64 (host golden images equal QEMU captures).
#![no_std]

#[cfg(test)]
extern crate std;
pub mod log_lines;
pub mod scenes;
#[cfg(test)]
mod tests;

pub use tindr_design::Color;
pub use tindr_font::{FP, Style};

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
        self.index(x, y).map(|i| self.px[i])
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && x < self.width && y < self.height)
            .then(|| (y * self.width + x) as usize)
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
            r.x.max(0),
            r.y.max(0),
            r.x.saturating_add(r.w).min(self.width),
            r.y.saturating_add(r.h).min(self.height),
        )
    }

    pub fn fill(&mut self, color: Color) {
        let c = rgb(color);
        let n = (self.width * self.height) as usize;
        self.px[..n].fill(c);
    }

    pub fn fill_rect(&mut self, r: Rect, color: Color) {
        let (x0, y0, x1, y1) = self.clip(r);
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
        let radius = radius.clamp(0, r.w.min(r.h) / 2);
        let (x0, y0, x1, y1) = self.clip(r);
        let fp = i64::from(FP);
        let rad = i64::from(radius) * fp;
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
                        let i = (yy * self.width + x) as usize;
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

    /// Draws `text` with its left end at `x` and baseline at `baseline` (1/256 px).
    /// Returns the pen position after the text.
    pub fn text(&mut self, text: &str, x: i32, baseline: i32, style: &Style, color: Color) -> i32 {
        tindr_font::draw_text(text, x, baseline, style, &mut |px, py, a| {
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
        let w = tindr_font::measure(text, style);
        let x = (centre_x - w / 2) / FP * FP;
        self.text(text, x, baseline, style, color);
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
        let mut y = baseline;
        for paragraph in text.split('\n') {
            // Greedy wrapping: the current line is paragraph[start..end].
            let mut line: Option<(usize, usize)> = None;
            for word in paragraph.split(' ').filter(|w| !w.is_empty()) {
                let ws = word.as_ptr() as usize - paragraph.as_ptr() as usize;
                let we = ws + word.len();
                line = match line {
                    None => Some((ws, we)),
                    Some((ls, _))
                        if tindr_font::measure(&paragraph[ls..we], style) <= max_width =>
                    {
                        Some((ls, we))
                    }
                    Some((ls, le)) => {
                        self.text(&paragraph[ls..le], x, y, style, color);
                        y += line_height;
                        Some((ws, we))
                    }
                };
            }
            if let Some((ls, le)) = line {
                self.text(&paragraph[ls..le], x, y, style, color);
            }
            y += line_height;
        }
        y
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

/// Integer UI scale for a screen: 1 up to 1600 px wide, 2 up to 3200, then 3.
pub fn scale_for(width: u32, height: u32) -> u32 {
    let short = width.min(height * 16 / 10);
    match short {
        0..=1600 => 1,
        1601..=3200 => 2,
        _ => 3,
    }
}
