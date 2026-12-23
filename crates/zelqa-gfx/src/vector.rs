// SPDX-License-Identifier: Apache-2.0
//! Anti-aliased vector paths, gradient paints, shadows and blur.
//!
//! Path coordinates are in 1/256 pixels ([`FP`]), the same unit as the font
//! rasteriser. All arithmetic is integer and rounded the same way on every
//! machine, so a scene gives the same pixels on the host, on x86-64 and on
//! AArch64.

use alloc::vec;

use crate::{BAYER, Canvas, Color, FP, Rect, dist_to_seg, isqrt, mix, rgb};

/// Maximum number of points (after curve flattening) in one [`Path`].
pub const MAX_POINTS: usize = 256;
/// Maximum number of contours (subpaths) in one [`Path`].
pub const MAX_CONTOURS: usize = 16;
/// Maximum number of colour stops in a gradient.
pub const MAX_STOPS: usize = 8;
/// Radius above which blur and shadow radii are clamped, in pixels.
pub const MAX_BLUR_RADIUS: i32 = 255;

/// A point in 1/256 pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Point { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Contour {
    start: u16,
    len: u16,
    closed: bool,
}

/// A vector path: straight lines and quadratic or cubic Bézier curves, flattened
/// at fixed integer steps as they are added.
///
/// A path holds at most [`MAX_POINTS`] flattened points and [`MAX_CONTOURS`]
/// contours; adding more sets [`Path::is_overflowed`] and keeps the points that
/// fit. Contours are filled with the non-zero winding rule, so a contour with
/// the opposite direction cuts a hole.
#[derive(Debug, Clone)]
pub struct Path {
    pts: [Point; MAX_POINTS],
    contours: [Contour; MAX_CONTOURS],
    n_pts: usize,
    n_contours: usize,
    current: Option<usize>,
    resume: Option<Point>,
    overflowed: bool,
}

impl Default for Path {
    fn default() -> Self {
        Self::new()
    }
}

/// Distance between curve flattening steps, in 1/256 px (four pixels).
const QUAD_STEP: i64 = 4 * FP as i64;
/// Distance between cubic flattening steps, in 1/256 px (six pixels).
const CUBIC_STEP: i64 = 6 * FP as i64;

fn seg_len(a: Point, b: Point) -> i64 {
    let (dx, dy) = (
        i64::from(b.x) - i64::from(a.x),
        i64::from(b.y) - i64::from(a.y),
    );
    isqrt(dx * dx + dy * dy)
}

/// Rounds `num / den` to nearest for either sign.
fn div_round(num: i64, den: i64) -> i64 {
    if num >= 0 {
        (num + den / 2) / den
    } else {
        -((-num + den / 2) / den)
    }
}

impl Path {
    pub const fn new() -> Self {
        const ZERO: Point = Point { x: 0, y: 0 };
        let contour = Contour {
            start: 0,
            len: 0,
            closed: false,
        };
        Path {
            pts: [ZERO; MAX_POINTS],
            contours: [contour; MAX_CONTOURS],
            n_pts: 0,
            n_contours: 0,
            current: None,
            resume: None,
            overflowed: false,
        }
    }

    /// A rectangle path with corners at (`x`, `y`) and (`x + w`, `y + h`), in 1/256 px.
    pub fn rect(x: i32, y: i32, w: i32, h: i32) -> Self {
        let mut p = Path::new();
        p.move_to(x, y)
            .line_to(x + w, y)
            .line_to(x + w, y + h)
            .line_to(x, y + h)
            .close();
        p
    }

    /// Whether anything was dropped because the path was full.
    pub fn is_overflowed(&self) -> bool {
        self.overflowed
    }

    /// Returns a copy of this flattened path with every point multiplied by
    /// `factor` (integer HiDPI scaling). A non-positive factor gives an empty
    /// path; coordinates saturate at the `i32` limits.
    pub fn scaled(&self, factor: i32) -> Path {
        if factor <= 0 {
            return Path::new();
        }
        let f = i64::from(factor);
        let scale = |v: i32| -> i32 {
            (i64::from(v) * f).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        };
        let mut out = Path {
            pts: [Point::new(0, 0); MAX_POINTS],
            contours: self.contours,
            n_pts: self.n_pts,
            n_contours: self.n_contours,
            current: self.current,
            resume: self.resume.map(|p| Point::new(scale(p.x), scale(p.y))),
            overflowed: self.overflowed,
        };
        for i in 0..self.n_pts {
            out.pts[i] = Point::new(scale(self.pts[i].x), scale(self.pts[i].y));
        }
        out
    }

    /// Number of flattened points stored.
    pub fn len(&self) -> usize {
        self.n_pts
    }

    /// Whether the path has no points.
    pub fn is_empty(&self) -> bool {
        self.n_pts == 0
    }

    /// Number of contours (subpaths).
    pub fn contour_count(&self) -> usize {
        self.n_contours
    }

    /// Bounds of the flattened points in 1/256 px: `(min_x, min_y, max_x, max_y)`.
    pub fn bounds(&self) -> Option<(i32, i32, i32, i32)> {
        let first = self.pts.first()?;
        if self.n_pts == 0 {
            return None;
        }
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
        for p in &self.pts[1..self.n_pts] {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        Some((min_x, min_y, max_x, max_y))
    }

    fn start_contour(&mut self, p: Point) -> bool {
        if self.n_contours >= MAX_CONTOURS || self.n_pts >= MAX_POINTS {
            self.overflowed = true;
            return false;
        }
        let i = self.n_contours;
        self.contours[i] = Contour {
            start: self.n_pts as u16,
            len: 1,
            closed: false,
        };
        self.pts[self.n_pts] = p;
        self.n_pts += 1;
        self.n_contours += 1;
        self.current = Some(i);
        true
    }

    fn push_point(&mut self, p: Point) -> bool {
        let Some(c) = self.current else {
            self.overflowed = true;
            return false;
        };
        if self.n_pts >= MAX_POINTS {
            self.overflowed = true;
            return false;
        }
        self.pts[self.n_pts] = p;
        self.n_pts += 1;
        self.contours[c].len += 1;
        true
    }

    fn last_point(&self) -> Option<Point> {
        let c = self.current?;
        let contour = self.contours[c];
        Some(self.pts[contour.start as usize + contour.len as usize - 1])
    }

    /// Starts a new contour at (`x`, `y`), in 1/256 px.
    pub fn move_to(&mut self, x: i32, y: i32) -> &mut Self {
        self.resume = None;
        self.start_contour(Point::new(x, y));
        self
    }

    /// Adds a line to (`x`, `y`). Without an open contour this becomes a move.
    pub fn line_to(&mut self, x: i32, y: i32) -> &mut Self {
        let p = Point::new(x, y);
        if self.current.is_none() {
            if let Some(r) = self.resume.take() {
                if self.start_contour(r) {
                    self.push_point(p);
                }
            } else {
                self.start_contour(p);
            }
            return self;
        }
        self.push_point(p);
        self
    }

    /// Adds a quadratic Bézier curve with control (`cx`, `cy`) and end (`x`, `y`).
    pub fn quad_to(&mut self, cx: i32, cy: i32, x: i32, y: i32) -> &mut Self {
        if self.current.is_none() {
            self.move_to(cx, cy);
        }
        let Some(p0) = self.last_point() else {
            return self;
        };
        let ctrl = Point::new(cx, cy);
        let end = Point::new(x, y);
        let l = seg_len(p0, ctrl) + seg_len(ctrl, end);
        let n = ((l + QUAD_STEP - 1) / QUAD_STEP).clamp(2, 32);
        for i in 1..=n {
            let w = n - i;
            let den = n * n;
            let px = div_round(
                i64::from(p0.x) * w * w + 2 * i64::from(ctrl.x) * w * i + i64::from(end.x) * i * i,
                den,
            ) as i32;
            let py = div_round(
                i64::from(p0.y) * w * w + 2 * i64::from(ctrl.y) * w * i + i64::from(end.y) * i * i,
                den,
            ) as i32;
            if !self.push_point(Point::new(px, py)) {
                break;
            }
        }
        self
    }

    /// Adds a cubic Bézier curve with controls (`c1x`, `c1y`) and (`c2x`, `c2y`)
    /// and end (`x`, `y`).
    #[allow(clippy::too_many_arguments)]
    pub fn cubic_to(
        &mut self,
        c1x: i32,
        c1y: i32,
        c2x: i32,
        c2y: i32,
        x: i32,
        y: i32,
    ) -> &mut Self {
        if self.current.is_none() {
            self.move_to(c1x, c1y);
        }
        let Some(p0) = self.last_point() else {
            return self;
        };
        let c1 = Point::new(c1x, c1y);
        let c2 = Point::new(c2x, c2y);
        let end = Point::new(x, y);
        let l = seg_len(p0, c1) + seg_len(c1, c2) + seg_len(c2, end);
        let n = ((l + CUBIC_STEP - 1) / CUBIC_STEP).clamp(4, 48);
        for i in 1..=n {
            let w = n - i;
            let den = n * n * n;
            let b0 = w * w * w;
            let b1 = 3 * w * w * i;
            let b2 = 3 * w * i * i;
            let b3 = i * i * i;
            let px = div_round(
                i64::from(p0.x) * b0
                    + i64::from(c1.x) * b1
                    + i64::from(c2.x) * b2
                    + i64::from(end.x) * b3,
                den,
            ) as i32;
            let py = div_round(
                i64::from(p0.y) * b0
                    + i64::from(c1.y) * b1
                    + i64::from(c2.y) * b2
                    + i64::from(end.y) * b3,
                den,
            ) as i32;
            if !self.push_point(Point::new(px, py)) {
                break;
            }
        }
        self
    }

    /// Closes the open contour. A later line starts a new contour at the start point.
    pub fn close(&mut self) -> &mut Self {
        if let Some(c) = self.current.take() {
            self.contours[c].closed = true;
            let start = self.contours[c].start as usize;
            self.resume = Some(self.pts[start]);
        }
        self
    }

    fn contour(&self, i: usize) -> &[Point] {
        let c = self.contours[i];
        let start = c.start as usize;
        &self.pts[start..start + c.len as usize]
    }

    fn winding_all(&self, x: i64, y: i64) -> i32 {
        let mut wind = 0;
        for i in 0..self.n_contours {
            wind += winding_of(self.contour(i), x, y);
        }
        wind
    }

    fn wind_and_dist(&self, x: i64, y: i64) -> (i32, i64) {
        let mut wind = 0;
        let mut best = i64::MAX;
        for i in 0..self.n_contours {
            let pts = self.contour(i);
            if pts.len() < 2 {
                continue;
            }
            wind += winding_of(pts, x, y);
            for j in 0..pts.len() {
                let a = pts[j];
                let b = pts[(j + 1) % pts.len()];
                best = best.min(dist_to_seg(
                    x,
                    y,
                    i64::from(a.x),
                    i64::from(a.y),
                    i64::from(b.x),
                    i64::from(b.y),
                ));
            }
        }
        (wind, best)
    }

    /// Anti-aliased coverage of pixel (`px`, `py`): 0..=255.
    fn fill_coverage(&self, px: i32, py: i32) -> u8 {
        const AA: i64 = 8;
        let fp = i64::from(FP);
        let cx = i64::from(px) * fp + fp / 2;
        let cy = i64::from(py) * fp + fp / 2;
        let (wind, best) = self.wind_and_dist(cx, cy);
        if best >= fp {
            return if wind != 0 { 255 } else { 0 };
        }
        let mut inside = 0i64;
        for sy in 0..AA {
            let sy_c = i64::from(py) * fp + (sy * 2 + 1) * fp / (2 * AA);
            for sx in 0..AA {
                let sx_c = i64::from(px) * fp + (sx * 2 + 1) * fp / (2 * AA);
                if self.winding_all(sx_c, sy_c) != 0 {
                    inside += 1;
                }
            }
        }
        ((inside * 255 + 32) / 64) as u8
    }

    fn pixel_bounds(&self, cw: i32, ch: i32, pad: i64) -> Option<(i32, i32, i32, i32)> {
        let (min_x, min_y, max_x, max_y) = self.bounds()?;
        if cw <= 0 || ch <= 0 {
            return None;
        }
        let fp = i64::from(FP);
        let x0 = (i64::from(min_x) - pad)
            .div_euclid(fp)
            .clamp(0, i64::from(cw) - 1) as i32;
        let y0 = (i64::from(min_y) - pad)
            .div_euclid(fp)
            .clamp(0, i64::from(ch) - 1) as i32;
        let x1 = (i64::from(max_x) + pad)
            .div_euclid(fp)
            .clamp(0, i64::from(cw) - 1) as i32;
        let y1 = (i64::from(max_y) + pad)
            .div_euclid(fp)
            .clamp(0, i64::from(ch) - 1) as i32;
        (x0 <= x1 && y0 <= y1).then_some((x0, y0, x1, y1))
    }
}

/// Non-zero winding of one contour about (`x`, `y`), both in 1/256 px.
fn winding_of(pts: &[Point], x: i64, y: i64) -> i32 {
    let n = pts.len();
    if n < 2 {
        return 0;
    }
    let mut wind = 0i32;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let (ax, ay) = (i64::from(a.x), i64::from(a.y));
        let (bx, by) = (i64::from(b.x), i64::from(b.y));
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

/// One colour stop in a gradient; `at` is in thousandths (0..=1000).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stop {
    pub at: u16,
    pub color: Color,
}

impl Stop {
    pub const fn new(at: u16, color: Color) -> Self {
        Stop { at, color }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stops {
    stops: [Stop; MAX_STOPS],
    n: usize,
}

impl Stops {
    const EMPTY: Stop = Stop {
        at: 0,
        color: Color::rgb(0, 0, 0),
    };

    fn new(stops: &[Stop]) -> Option<Self> {
        if stops.len() < 2 || stops.len() > MAX_STOPS {
            return None;
        }
        let mut arr = [Self::EMPTY; MAX_STOPS];
        let mut prev: Option<u16> = None;
        for (i, &s) in stops.iter().enumerate() {
            if s.at > 1000 || prev.is_some_and(|p| s.at <= p) {
                return None;
            }
            arr[i] = s;
            prev = Some(s.at);
        }
        Some(Stops {
            stops: arr,
            n: stops.len(),
        })
    }

    /// Colour at `t` (0..=1000), interpolated with ordered dithering.
    fn sample(&self, t: u16, d: u32) -> u32 {
        let t = t.min(1000);
        let first = self.stops[0];
        let last = self.stops[self.n - 1];
        if t <= first.at {
            return shade(first.color, d);
        }
        if t >= last.at {
            return shade(last.color, d);
        }
        let mut i = 0;
        while i + 1 < self.n && self.stops[i + 1].at <= t {
            i += 1;
        }
        let a = self.stops[i];
        let b = self.stops[i + 1];
        let span = i64::from(b.at - a.at);
        let f = i64::from(t - a.at);
        let ch = |ca: u8, cb: u8| -> u32 {
            let v = (i64::from(ca) * span * 16 + (i64::from(cb) - i64::from(ca)) * f * 16) / span;
            ((v as u32 + d) / 16).min(255)
        };
        (ch(a.color.r, b.color.r) << 16)
            | (ch(a.color.g, b.color.g) << 8)
            | ch(a.color.b, b.color.b)
    }
}

fn shade(c: Color, d: u32) -> u32 {
    let q = |v: u8| ((u32::from(v) * 16 + d) / 16).min(255);
    (q(c.r) << 16) | (q(c.g) << 8) | q(c.b)
}

/// A gradient between two points in 1/256 px, with 2–8 colour stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearGradient {
    from: Point,
    to: Point,
    stops: Stops,
}

impl LinearGradient {
    /// `None` if there are fewer than two or more than [`MAX_STOPS`] stops, if
    /// the stop positions are not strictly increasing within 0..=1000, or if
    /// both points are equal.
    pub fn new(from: Point, to: Point, stops: &[Stop]) -> Option<Self> {
        if from.x == to.x && from.y == to.y {
            return None;
        }
        Some(LinearGradient {
            from,
            to,
            stops: Stops::new(stops)?,
        })
    }

    fn param(&self, x: i32, y: i32) -> u16 {
        let fp = i64::from(FP);
        let px = i64::from(x) * fp + fp / 2;
        let py = i64::from(y) * fp + fp / 2;
        let (fx, fy) = (i64::from(self.from.x), i64::from(self.from.y));
        let dx = i64::from(self.to.x) - fx;
        let dy = i64::from(self.to.y) - fy;
        let den = dx * dx + dy * dy;
        let dot = (px - fx) * dx + (py - fy) * dy;
        (dot.clamp(0, den) * 1000 / den) as u16
    }
}

/// A radial gradient from `center` out to `radius`, in 1/256 px.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadialGradient {
    center: Point,
    radius: i32,
    stops: Stops,
}

impl RadialGradient {
    /// `None` if `radius` is not positive or the stops are invalid.
    pub fn new(center: Point, radius: i32, stops: &[Stop]) -> Option<Self> {
        if radius <= 0 {
            return None;
        }
        Some(RadialGradient {
            center,
            radius,
            stops: Stops::new(stops)?,
        })
    }

    fn param(&self, x: i32, y: i32) -> u16 {
        let fp = i64::from(FP);
        let dx = i64::from(x) * fp + fp / 2 - i64::from(self.center.x);
        let dy = i64::from(y) * fp + fp / 2 - i64::from(self.center.y);
        let dist = isqrt(dx * dx + dy * dy);
        let r = i64::from(self.radius);
        (dist.clamp(0, r) * 1000 / r) as u16
    }
}

/// How a path is painted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paint {
    Solid(Color),
    Linear(LinearGradient),
    Radial(RadialGradient),
}

impl From<Color> for Paint {
    fn from(color: Color) -> Self {
        Paint::Solid(color)
    }
}

impl From<LinearGradient> for Paint {
    fn from(g: LinearGradient) -> Self {
        Paint::Linear(g)
    }
}

impl From<RadialGradient> for Paint {
    fn from(g: RadialGradient) -> Self {
        Paint::Radial(g)
    }
}

impl Paint {
    fn color_at(&self, x: i32, y: i32) -> u32 {
        let d = BAYER[(y & 3) as usize][(x & 3) as usize];
        match self {
            Paint::Solid(c) => rgb(*c),
            Paint::Linear(g) => g.stops.sample(g.param(x, y), d),
            Paint::Radial(g) => g.stops.sample(g.param(x, y), d),
        }
    }
}

fn blend_px(dst: u32, color: u32, a: u32) -> u32 {
    if a == 255 {
        color
    } else {
        mix(dst, color, a as u8)
    }
}

fn coverage_alpha(cov: u8, alpha: u8) -> u32 {
    (u32::from(cov) * u32::from(alpha) + 127) / 255
}

/// Pixel bounds of the drop-shadow mask: `(origin_x, origin_y, w, h)`.
fn shadow_mask(path: &Path, blur_radius: i32) -> Option<(i32, i32, i32, i32)> {
    let (min_x, min_y, max_x, max_y) = path.bounds()?;
    let fp = i64::from(FP);
    let r = i64::from(blur_radius.clamp(0, MAX_BLUR_RADIUS));
    let pad = (r + 1) * fp;
    let x0 = (i64::from(min_x) - pad).div_euclid(fp) as i32;
    let y0 = (i64::from(min_y) - pad).div_euclid(fp) as i32;
    let x1 = (i64::from(max_x) + pad).div_euclid(fp) as i32 + 1;
    let y1 = (i64::from(max_y) + pad).div_euclid(fp) as i32 + 1;
    let w = x1.checked_sub(x0)?;
    let h = y1.checked_sub(y0)?;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some((x0, y0, w, h))
}

/// Number of bytes [`Canvas::shadow`] needs for `path` with `blur_radius`.
pub fn shadow_scratch_len(path: &Path, blur_radius: i32) -> Option<usize> {
    let (_, _, w, h) = shadow_mask(path, blur_radius)?;
    (w as usize).checked_mul(h as usize)
}

/// Number of pixels [`Canvas::blur`] needs for `region` (before clipping).
pub fn blur_scratch_len(region: Rect) -> usize {
    let w = region.w.max(0) as usize;
    let h = region.h.max(0) as usize;
    w.saturating_mul(h)
}

/// In-place box blur of a single-channel mask along both axes, three passes.
fn box_blur_u8(data: &mut [u8], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 {
        return;
    }
    let r = radius.min(MAX_BLUR_RADIUS as usize);
    for _ in 0..3 {
        box_axis_u8(data, w, h, r, true);
        box_axis_u8(data, w, h, r, false);
    }
}

fn box_axis_u8(data: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let win = 2 * r + 1;
    let mut ring = [0u32; 2 * MAX_BLUR_RADIUS as usize + 1];
    let (outer, inner) = if horizontal { (h, w) } else { (w, h) };
    let max_pos = inner as isize - 1;
    for line in 0..outer {
        let idx = |k: usize| {
            if horizontal {
                line * w + k
            } else {
                k * w + line
            }
        };
        // The window is clamped at both edges, so a uniform line stays exact.
        let mut sum: u32 = (0..win)
            .map(|k| {
                let pos = (k as isize - r as isize).clamp(0, max_pos) as usize;
                u32::from(data[idx(pos)])
            })
            .sum();
        for x in 0..inner {
            let i = idx(x);
            let orig = u32::from(data[i]);
            ring[x % win] = orig;
            data[i] = ((sum + win as u32 / 2) / win as u32) as u8;
            if x + 1 >= inner {
                break;
            }
            let rem_pos = (x as isize - r as isize).clamp(0, max_pos) as usize;
            let rem_val = if rem_pos == x {
                orig
            } else {
                ring[rem_pos % win]
            };
            sum -= rem_val;
            let add_pos = (x as isize + r as isize + 1).min(max_pos) as usize;
            sum += u32::from(data[idx(add_pos)]);
        }
    }
}

/// In-place box blur of 0x00RRGGBB pixels, three passes of both axes.
/// Three box blurs along each axis, close to a Gaussian.
fn box_blur_rgb(data: &mut [u32], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 {
        return;
    }
    let r = radius.min(MAX_BLUR_RADIUS as usize);
    let mut line = vec![0u64; w];
    let mut rows = vec![0u32; w * (2 * r + 1)];
    for _ in 0..3 {
        for row in data.chunks_exact_mut(w) {
            box_row(row, &mut line, r);
        }
        box_columns(data, w, h, &mut line, &mut rows, r);
    }
}

/// The three channels of a pixel, 21 bits apart, so that they can be summed at once.
fn spread(p: u32) -> u64 {
    let p = u64::from(p);
    (p & 0xff_0000) << 26 | (p & 0xff00) << 13 | (p & 0xff)
}

/// Divides each channel of a sum over `win` pixels by `win`, rounded.
struct Mean {
    half: u64,
    inverse: u64,
}

impl Mean {
    fn new(win: usize) -> Self {
        let win = win as u64;
        // Exact: the largest sum is 511 pixels of 255, far below 2^32 / win.
        Mean {
            half: win / 2 * (1 | 1 << 21 | 1 << 42),
            inverse: (1 << 32) / win + 1,
        }
    }

    fn of(&self, sum: u64) -> u32 {
        let sum = sum + self.half;
        let channel = |shift: u32| ((((sum >> shift) & 0x1f_ffff) * self.inverse) >> 32) as u32;
        channel(42) << 16 | channel(21) << 8 | channel(0)
    }
}

fn box_row(row: &mut [u32], line: &mut [u64], r: usize) {
    for (to, &from) in line.iter_mut().zip(row.iter()) {
        *to = spread(from);
    }
    let last = row.len() - 1;
    let mean = Mean::new(2 * r + 1);
    let mut sum = line[0] * (r as u64 + 1);
    for k in 1..=r {
        sum += line[k.min(last)];
    }
    for (x, out) in row.iter_mut().enumerate() {
        *out = mean.of(sum);
        sum += line[(x + r + 1).min(last)];
        sum -= line[x.saturating_sub(r)];
    }
}

/// The same down the columns, a whole row at a time: `sums` holds one sum for each
/// column and `rows` the rows that are overwritten but still inside the window.
fn box_columns(data: &mut [u32], w: usize, h: usize, sums: &mut [u64], rows: &mut [u32], r: usize) {
    let (last, win) = (h - 1, 2 * r + 1);
    let mean = Mean::new(win);
    for (sum, &p) in sums.iter_mut().zip(&data[..w]) {
        *sum = spread(p) * (r as u64 + 1);
    }
    for k in 1..=r {
        let at = k.min(last) * w;
        for (sum, &p) in sums.iter_mut().zip(&data[at..at + w]) {
            *sum += spread(p);
        }
    }
    for y in 0..h {
        let slot = y % win * w;
        let (here, below) = data[y * w..].split_at_mut(w);
        rows[slot..slot + w].copy_from_slice(here);
        for (out, &sum) in here.iter_mut().zip(sums.iter()) {
            *out = mean.of(sum);
        }
        let leaving = y.saturating_sub(r) % win * w;
        let entering = (y + r + 1).min(last);
        // The last row may already be overwritten; its original is among `rows`.
        let entering = if entering > y {
            let at = (entering - y - 1) * w;
            &below[at..at + w]
        } else {
            &rows[slot..slot + w]
        };
        for ((sum, &new), &old) in sums
            .iter_mut()
            .zip(entering)
            .zip(&rows[leaving..leaving + w])
        {
            *sum = *sum + spread(new) - spread(old);
        }
    }
}

impl Canvas<'_> {
    /// Fills `path` with `paint` (a [`Color`] or a gradient), anti-aliased with
    /// 8×8 sub-pixel coverage, using the non-zero winding rule.
    pub fn fill_path(&mut self, path: &Path, paint: impl Into<Paint>, alpha: u8) {
        if alpha == 0 || path.is_empty() {
            return;
        }
        let paint = paint.into();
        let pad = i64::from(FP);
        let Some((x0, y0, x1, y1)) = path.pixel_bounds(self.width, self.height, pad) else {
            return;
        };
        for py in y0..=y1 {
            for px in x0..=x1 {
                let cov = path.fill_coverage(px, py);
                if cov == 0 {
                    continue;
                }
                let a = coverage_alpha(cov, alpha);
                if a == 0 {
                    continue;
                }
                let color = paint.color_at(px, py);
                let Some(i) = self.index(px, py) else {
                    continue;
                };
                self.px[i] = blend_px(self.px[i], color, a);
            }
        }
    }

    /// Strokes `path` with round caps and joins; `width` is in 1/256 px.
    pub fn stroke_path(&mut self, path: &Path, width: i32, paint: impl Into<Paint>, alpha: u8) {
        if alpha == 0 || path.is_empty() {
            return;
        }
        let paint = paint.into();
        let fp = i64::from(FP);
        let r = i64::from(width.max(1)) / 2;
        let pad = r + fp;
        let Some((x0, y0, x1, y1)) = path.pixel_bounds(self.width, self.height, pad) else {
            return;
        };
        for py in y0..=y1 {
            for px in x0..=x1 {
                let cx = i64::from(px) * fp + fp / 2;
                let cy = i64::from(py) * fp + fp / 2;
                let mut best = i64::MAX;
                for ci in 0..path.n_contours {
                    let pts = path.contour(ci);
                    if pts.len() < 2 {
                        continue;
                    }
                    let edges = if path.contours[ci].closed {
                        pts.len()
                    } else {
                        pts.len() - 1
                    };
                    for j in 0..edges {
                        let a = pts[j];
                        let b = pts[(j + 1) % pts.len()];
                        let d = dist_to_seg(
                            cx,
                            cy,
                            i64::from(a.x),
                            i64::from(a.y),
                            i64::from(b.x),
                            i64::from(b.y),
                        );
                        if d < best {
                            best = d;
                        }
                    }
                }
                if best == i64::MAX {
                    continue;
                }
                let cov = (fp / 2 - (best - r)).clamp(0, fp);
                if cov == 0 {
                    continue;
                }
                let cov8 = (cov * 255 / fp) as u8;
                let a = coverage_alpha(cov8, alpha);
                if a == 0 {
                    continue;
                }
                let color = paint.color_at(px, py);
                let Some(i) = self.index(px, py) else {
                    continue;
                };
                self.px[i] = blend_px(self.px[i], color, a);
            }
        }
    }

    /// Draws a soft drop shadow of `path`: the shape moved by `offset` pixels
    /// and blurred by `blur_radius` pixels, in `color` with `alpha`.
    ///
    /// `scratch` must hold at least [`shadow_scratch_len`] bytes; if it is
    /// smaller this returns `false` and draws nothing. Returns `true` otherwise.
    pub fn shadow(
        &mut self,
        path: &Path,
        offset: (i32, i32),
        blur_radius: i32,
        color: Color,
        alpha: u8,
        scratch: &mut [u8],
    ) -> bool {
        if alpha == 0 || path.is_empty() {
            return true;
        }
        let Some((ox, oy, w, h)) = shadow_mask(path, blur_radius) else {
            return true;
        };
        let (wu, hu) = (w as usize, h as usize);
        let Some(need) = wu.checked_mul(hu) else {
            return false;
        };
        if scratch.len() < need {
            return false;
        }
        let mask = &mut scratch[..need];
        for my in 0..h {
            for mx in 0..w {
                mask[my as usize * wu + mx as usize] = path.fill_coverage(ox + mx, oy + my);
            }
        }
        box_blur_u8(mask, wu, hu, blur_radius.clamp(0, MAX_BLUR_RADIUS) as usize);
        let c = rgb(color);
        let (dx, dy) = offset;
        for my in 0..h {
            let cy = oy + my + dy;
            if cy < 0 || cy >= self.height {
                continue;
            }
            for mx in 0..w {
                let m = mask[my as usize * wu + mx as usize];
                if m == 0 {
                    continue;
                }
                let cx = ox + mx + dx;
                if cx < 0 || cx >= self.width {
                    continue;
                }
                let a = (u32::from(m) * u32::from(alpha) + 127) / 255;
                if a == 0 {
                    continue;
                }
                let Some(i) = self.index(cx, cy) else {
                    continue;
                };
                self.px[i] = blend_px(self.px[i], c, a);
            }
        }
        true
    }

    /// Like [`Self::blur`], for large radii: the blur itself runs on a picture `shrink`
    /// times smaller each way, which is then drawn back smoothly. The eye cannot tell,
    /// and it takes a fraction of the time.
    pub fn soft_blur(&mut self, region: Rect, radius: i32, shrink: i32) {
        let (x0, y0, x1, y1) = self.clip(region);
        if x1 <= x0 || y1 <= y0 || radius <= 0 || shrink < 1 {
            return;
        }
        // More would overflow the 21 bits a channel has in a sum.
        let f = shrink.min(16) as usize;
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let (sw, sh) = (w.div_ceil(f), h.div_ceil(f));
        let start = |y: usize| (y0 as usize + y) * self.width as usize + x0 as usize;
        let mut small = vec![0u32; sw * sh];
        let mut sums = vec![0u64; sw];
        for (sy, out) in small.chunks_exact_mut(sw).enumerate() {
            sums.fill(0);
            let rows = sy * f..((sy + 1) * f).min(h);
            let count = rows.len();
            for y in rows {
                let row = &self.px[start(y)..start(y) + w];
                for (sum, cell) in sums.iter_mut().zip(row.chunks(f)) {
                    *sum += cell.iter().map(|&p| spread(p)).sum::<u64>();
                }
            }
            let full = Mean::new(f * count);
            let edge = Mean::new((w - (sw - 1) * f) * count);
            for (sx, (out, &sum)) in out.iter_mut().zip(&sums).enumerate() {
                *out = if sx + 1 == sw { &edge } else { &full }.of(sum);
            }
        }
        box_blur_rgb(&mut small, sw, sh, (radius as usize / f).max(1));

        // Each pixel lies between four small ones, whose centres are `f` apart.
        // Positions are in 1/256 of a small pixel.
        let place = |v: usize, n: usize| {
            let at = ((2 * v + 1) * 128 / f).saturating_sub(128);
            let cell = (at / 256).min(n - 1);
            (cell, (cell + 1).min(n - 1), (at % 256) as u64)
        };
        // Lanes of 21 bits hold a channel times 256.
        let blend = |a: u64, b: u64, t: u64| a * (256 - t) + b * t;
        let eight = |v: u64| (v >> 8) & (0xff | 0xff << 21 | 0xff << 42);
        let columns: vec::Vec<(usize, usize, u64)> = (0..w).map(|x| place(x, sw)).collect();
        let mut line = vec![0u64; sw];
        for y in 0..h {
            let (above, below, t) = place(y, sh);
            let (a, b) = (&small[above * sw..][..sw], &small[below * sw..][..sw]);
            for ((out, &a), &b) in line.iter_mut().zip(a).zip(b) {
                *out = eight(blend(spread(a), spread(b), t));
            }
            let from = (y0 as usize + y) * self.width as usize + x0 as usize;
            for (out, &(a, b, t)) in self.px[from..from + w].iter_mut().zip(&columns) {
                let v = eight(blend(line[a], line[b], t));
                *out = (v >> 26) as u32 & 0xff_0000 | (v >> 13) as u32 & 0xff00 | v as u32 & 0xff;
            }
        }
    }

    /// Blurs the pixels inside `region` in place with a box blur in three
    /// passes (Gaussian-like, radius in pixels, clamped to [`MAX_BLUR_RADIUS`]).
    ///
    /// `scratch` must hold at least [`blur_scratch_len`] pixels; if it is
    /// smaller this returns `false` and leaves the canvas unchanged.
    pub fn blur(&mut self, region: Rect, radius: i32, scratch: &mut [u32]) -> bool {
        let (x0, y0, x1, y1) = self.clip(region);
        let (w, h) = (x1 - x0, y1 - y0);
        if w <= 0 || h <= 0 || radius <= 0 {
            return true;
        }
        let (wu, hu) = (w as usize, h as usize);
        let Some(need) = wu.checked_mul(hu) else {
            return false;
        };
        if scratch.len() < need {
            return false;
        }
        let buf = &mut scratch[..need];
        for y in 0..hu {
            let row = (y as i32 + y0) as usize * self.width as usize + x0 as usize;
            buf[y * wu..(y + 1) * wu].copy_from_slice(&self.px[row..row + wu]);
        }
        box_blur_rgb(buf, wu, hu, radius.clamp(0, MAX_BLUR_RADIUS) as usize);
        for y in 0..hu {
            let row = (y as i32 + y0) as usize * self.width as usize + x0 as usize;
            self.px[row..row + wu].copy_from_slice(&buf[y * wu..(y + 1) * wu]);
        }
        true
    }
}

#[cfg(test)]
#[path = "vector_tests.rs"]
mod tests;
