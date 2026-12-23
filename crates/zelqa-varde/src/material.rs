// SPDX-License-Identifier: Apache-2.0
//! `material honey|metal` of a Varde canvas: what was drawn is read as the outline of a
//! liquid, which is given a thickness, a surface and light. Metal Honey (D54), after the
//! reference drawing of the Varde preview, worked out on the processor.

use crate::math::{floor, sin, sqrt};
use alloc::vec;
use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Material {
    Honey,
    Metal,
}

type Colour = [f32; 3];

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = clamp01((v - from) / (to - from));
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: Colour, b: Colour, t: f32) -> Colour {
    core::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn add(a: Colour, b: Colour, by: f32) -> Colour {
    core::array::from_fn(|i| a[i] + b[i] * by)
}

fn dot(a: Colour, b: Colour) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(v: Colour) -> Colour {
    let long = sqrt(f64::from(dot(v, v))) as f32;
    let long = long.max(1e-6);
    [v[0] / long, v[1] / long, v[2] / long]
}

fn wave(v: f32) -> f32 {
    sin(f64::from(v)) as f32
}

/// `base` to a whole power.
fn power(mut base: f32, mut to: u32) -> f32 {
    let mut out = 1.0;
    while to > 0 {
        if to & 1 == 1 {
            out *= base;
        }
        base *= base;
        to >>= 1;
    }
    out
}

/// e to the `-v`, for `v` of 0 and more: near enough for a soft lamp.
fn fall(v: f32) -> f32 {
    if v > 16.0 {
        return 0.0;
    }
    power(1.0 - v / 64.0, 64)
}

/// A field of numbers the size of the picture.
struct Field {
    w: usize,
    h: usize,
    at: Vec<f32>,
}

impl Field {
    fn get(&self, x: isize, y: isize) -> f32 {
        let x = x.clamp(0, self.w as isize - 1) as usize;
        let y = y.clamp(0, self.h as isize - 1) as usize;
        self.at[y * self.w + x]
    }

    /// Soft as through a lens: three times the mean of `reach` to each side, both ways.
    fn blur(&mut self, reach: usize) {
        let (w, h) = (self.w, self.h);
        let mut line = vec![0.0f32; w.max(h)];
        for _ in 0..3 {
            for y in 0..h {
                mean(&mut self.at, y * w, 1, w, reach, &mut line);
            }
            for x in 0..w {
                mean(&mut self.at, x, w, h, reach, &mut line);
            }
        }
    }
}

/// The mean around each of `count` numbers that lie `step` apart from `first`.
fn mean(at: &mut [f32], first: usize, step: usize, count: usize, reach: usize, line: &mut [f32]) {
    for (i, v) in line.iter_mut().take(count).enumerate() {
        *v = at[first + i * step];
    }
    let span = (2 * reach + 1) as f32;
    let edge = |i: isize| line[i.clamp(0, count as isize - 1) as usize];
    let reach = reach as isize;
    let mut sum: f32 = (-reach..=reach).map(edge).sum();
    for i in 0..count as isize {
        at[first + i as usize * step] = sum / span;
        sum += edge(i + reach + 1) - edge(i - reach);
    }
}

/// A studio: a bright sky, a sharp horizon, a dark floor and two lamps.
fn studio(r: Colour) -> Colour {
    let sky = mix(
        [0.62, 0.68, 0.78],
        [0.97, 0.98, 1.0],
        smooth(0.05, 0.8, r[1]),
    );
    let floor_ = mix(
        [0.42, 0.38, 0.36],
        [0.03, 0.04, 0.07],
        smooth(-0.75, -0.08, r[1]),
    );
    let mut c = mix(floor_, sky, smooth(-0.07, 0.05, r[1]));
    let lamp = fall((r[0] + 0.5) * (r[0] + 0.5) * 16.0 + (r[1] - 0.45) * (r[1] - 0.45) * 34.0);
    c = add(c, [1.0, 1.0, 1.0], lamp * 1.4);
    let strip = fall((r[0] - 0.72) * (r[0] - 0.72) * 70.0) * smooth(-0.2, 0.5, r[1]);
    add(c, [0.8, 0.88, 1.0], strip)
}

/// The colour and cover of a place inside the liquid. `at` counts from the lower left in
/// the app's own units, `up` is how far up the picture it is (0 to 1), `high` how high the
/// surface stands and `slope` how it leans.
fn shade(
    material: Material,
    at: (f32, f32),
    up: f32,
    high: f32,
    slope: (f32, f32),
) -> (Colour, f32) {
    let (x, y) = at;
    // Slow folds in the surface, so that a flat part is not a flat colour.
    let folds = (
        wave(y * 0.047 + wave(x * 0.031) * 2.0) * 0.11,
        wave(x * 0.039 + wave(y * 0.027) * 2.4 + core::f32::consts::FRAC_PI_2) * 0.11,
    );
    let lean = match material {
        Material::Metal => (folds.0, folds.1),
        // Long streaks that run down, as in honey that is flowing.
        Material::Honey => (
            wave(x * 0.11 + wave(y * 0.019) * 3.1 + core::f32::consts::FRAC_PI_2) * 0.22,
            folds.1 * 0.6,
        ),
    };
    let n = unit([
        -slope.0 * 5.5 + lean.0 * high,
        -slope.1 * 5.5 + lean.1 * high,
        1.0,
    ]);
    // The eye looks straight at the glass.
    let r = [
        2.0 * n[2] * n[0],
        2.0 * n[2] * n[1],
        2.0 * n[2] * n[2] - 1.0,
    ];
    let key = unit([-0.5, 0.65, 0.6]);
    let back = unit([0.6, 0.25, 0.75]);
    let to_key = dot(r, key).max(0.0);
    let to_back = dot(r, back).max(0.0);
    let rim = 1.0 - n[2].max(0.0);
    let fresnel = rim * rim * sqrt(f64::from(rim)) as f32;
    match material {
        Material::Honey => {
            let s1 = wave(x * 0.11 + wave(y * 0.019) * 3.1 + wave(x * 0.043) * 1.7);
            let s2 = wave(x * 0.047 - wave(y * 0.031 + x * 0.012) * 2.3);
            let streak = s1 * 0.6 + s2 * 0.4;
            // Light through honey: gold where it is thin, deep amber where thick.
            let thick = (high * 0.95 + streak * 0.2 - (up - 0.5) * 0.15).clamp(0.0, 1.25);
            let gold = [1.0, 0.76, 0.16];
            let amber = [0.83, 0.42, 0.015];
            let deep = [0.42, 0.14, 0.0];
            let mut c = if thick < 0.62 {
                mix(gold, amber, thick / 0.62)
            } else {
                mix(amber, deep, (thick - 0.62) / 0.55)
            };
            // It gathers light towards the side away from the lamp.
            let glow = dot(unit([n[0], n[1], 0.35]), unit([0.45, -0.75, 0.35])).max(0.0);
            c = add(c, [1.0, 0.68, 0.12], power(glow, 3) * rim * 0.85);
            c = add(c, [0.5, 0.3, 0.02], power(streak.max(0.0), 3) * high);
            c = mix(c, [0.34, 0.12, 0.0], fresnel * 0.55);
            let room = studio(r);
            let warm = [room[0], room[1] * 0.88, room[2] * 0.62];
            c = add(c, warm, 0.035 + fresnel * 0.28);
            let shine =
                power(to_key, 140) * 1.6 + power(to_key, 18) * 0.14 + power(to_back, 220) * 0.9;
            c = add(c, [1.0, 0.96, 0.82], shine);
            (c, clamp01(0.76 + 0.21 * thick + shine))
        }
        Material::Metal => {
            let turned = unit([
                r[0] + folds.0,
                r[1] + (up - 0.55) * 0.55 + folds.1 * 1.4,
                r[2],
            ]);
            let room = studio(turned);
            let mut c = [room[0] * 0.9, room[1] * 0.93, room[2] * 0.98];
            let lit = 0.55 + 0.45 * smooth(0.0, 0.6, high);
            c = [c[0] * lit, c[1] * lit, c[2] * lit];
            let shine = power(to_key, 70) * 1.3 + power(to_back, 140) * 0.8;
            c = add(c, [1.0, 1.0, 1.0], shine);
            (mix(c, [0.04, 0.05, 0.08], fresnel * 0.45), 1.0)
        }
    }
}

/// Turns the shapes in `px` (`0xAARRGGBB`, multiplied by the alpha) into the liquid,
/// `k` screen pixels to each of the app's units.
pub(crate) fn liquid(px: &mut [u32], w: i32, h: i32, k: i32, material: Material) {
    let (wide, high) = (w.max(0) as usize, h.max(0) as usize);
    if wide == 0 || high == 0 || px.len() < wide * high {
        return;
    }
    let k = k.max(1) as usize;
    // Only around what was drawn: the liquid reaches no further.
    let reach = 40 * k;
    let (mut left, mut top, mut right, mut bottom) = (wide, high, 0, 0);
    for (i, p) in px.iter().take(wide * high).enumerate() {
        if p >> 24 != 0 {
            let (x, y) = (i % wide, i / wide);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
        }
    }
    if right == 0 {
        return;
    }
    let (left, top) = (left.saturating_sub(reach), top.saturating_sub(reach));
    let (right, bottom) = ((right + reach).min(wide), (bottom + reach).min(high));
    let (bw, bh) = (right - left, bottom - top);
    let mut goo = Field {
        w: bw,
        h: bh,
        at: Vec::with_capacity(bw * bh),
    };
    for y in top..bottom {
        let row = &px[y * wide + left..y * wide + right];
        goo.at.extend(row.iter().map(|p| (p >> 24) as f32 / 255.0));
    }
    // Shapes that are near each other run together.
    goo.blur(4 * k);
    // The thickness: the dome over what is inside the outline.
    let mut dome = Field {
        w: bw,
        h: bh,
        at: goo.at.iter().map(|&a| smooth(0.34, 0.4, a)).collect(),
    };
    dome.blur(8 * k);
    let height = |x: isize, y: isize| {
        let m = dome.get(x, y);
        (sqrt(f64::from(clamp01(m * 2.0 - 1.0))) as f32) * 0.75 + m * 0.25
    };
    let step = 2 * k as isize;
    let unit_of = 1.0 / k as f32;
    for y in 0..bh {
        for x in 0..bw {
            let (ix, iy) = (x as isize, y as isize);
            let mask = smooth(0.32, 0.42, goo.at[y * bw + x]);
            // A soft shadow below and to the right.
            let cast = smooth(0.1, 0.9, dome.get(ix - 5 * k as isize, iy - 9 * k as isize)) * 0.45;
            let (colour, cover) = if mask > 0.0 {
                let slope = (
                    height(ix + step, iy) - height(ix - step, iy),
                    height(ix, iy - step) - height(ix, iy + step),
                );
                let row = top + y;
                let at = ((left + x) as f32 * unit_of, (high - row) as f32 * unit_of);
                let up = 1.0 - row as f32 / high as f32;
                let (c, alpha) = shade(material, at, up, height(ix, iy), slope);
                (c, mask * alpha)
            } else {
                ([0.0; 3], 0.0)
            };
            let all = cover + cast * (1.0 - cover);
            let byte = |v: f32| floor(f64::from(clamp01(v)) * 255.0 + 0.5) as u32;
            px[(top + y) * wide + left + x] = byte(all) << 24
                | byte(clamp01(colour[0]) * cover) << 16
                | byte(clamp01(colour[1]) * cover) << 8
                | byte(clamp01(colour[2]) * cover);
        }
    }
}
