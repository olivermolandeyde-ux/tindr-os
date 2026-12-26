// SPDX-License-Identifier: Apache-2.0
//! The materials ZELQA is made of: shadow, glass, metal, cards and wells. The desktop and
//! the host of the apps draw with the same ones, so that they look like one system.
#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use zelqa_design::{Color, Palette};
use zelqa_gfx::{Canvas, FP, Rect};

/// What is written on bright and on dark metal.
const INK_DARK: Color = hex(0x000f_151b);
const INK_LIGHT: Color = hex(0x00ee_f3f7);
/// Polished chrome in stripes from top to bottom: position in thousandths and grey-blue.
const SATIN: [(i32, u32); 5] = [
    (0, 0x00fb_fdfe),
    (220, 0x00dd_e5ec),
    (520, 0x00b3_c0cb),
    (560, 0x00a4_b2be),
    (1000, 0x00e3_eaf0),
];
/// Dark titanium, the same light on a dark metal.
const TITANIUM: [(i32, u32); 5] = [
    (0, 0x0069_7580),
    (220, 0x0043_4d57),
    (520, 0x0023_2a31),
    (560, 0x001a_2026),
    (1000, 0x0039_424b),
];

pub const fn hex(v: u32) -> Color {
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// A soft drop shadow under `r`: it fades out evenly, whatever its size. What `r`
/// covers gets none, so glass on top stays clear.
pub fn shadow(
    c: &mut Canvas<'_>,
    p: &Palette,
    r: Rect,
    radius: i32,
    (drop, blur): (i32, i32),
    alpha: u8,
) {
    let radius = radius.min(r.w / 2).min(r.h / 2).max(0);
    let (reach, inner) = (blur, blur / 2);
    let span = (reach + inner).max(1);
    // Twice the distance from the shape's straight core, per axis.
    let past = |v: i32, side: i32| {
        let v = 2 * v + 1;
        (2 * radius - v).max(v - 2 * (side - radius))
    };
    for y in -reach..r.h + reach {
        let row = r.y + drop + y;
        // Nothing under the shape itself: glass there would show it as stripes.
        let own = row - r.y;
        let covered = if own >= radius && own < r.h - radius {
            0..r.w
        } else if own >= 0 && own < r.h {
            radius..r.w - radius
        } else {
            0..0
        };
        for x in (-reach..covered.start).chain(covered.end..r.w + reach) {
            let at = r.x + x;
            let (dx, dy) = (past(x, r.w), past(y, r.h));
            // Signed distance to the edge, in quarter pixels.
            let d = if dx > 0 && dy > 0 {
                let (dx, dy) = (i64::from(dx), i64::from(dy));
                zelqa_gfx::isqrt(4 * (dx * dx + dy * dy)) as i32 - 4 * radius
            } else {
                2 * dx.max(dy) - 4 * radius
            };
            let t = (4 * reach - d).clamp(0, 4 * span) * 256 / (4 * span);
            // Smoothstep: no edge where it starts or ends.
            let fade = t * t * (768 - 2 * t) / (256 * 256);
            let mut a = (i32::from(alpha) * fade * 3 / (256 * 4)).clamp(0, 255);
            if own >= 0 && own < r.h && x >= 0 && x < r.w {
                a = a * i32::from(255 - round_cover(r.w, r.h, radius, x, own)) / 255;
            }
            if a > 0 {
                c.blend(at, row, p.shadow, a as u8);
            }
        }
    }
}

/// Smoked glass: what is behind is blurred and tinted, with a light top edge
/// and a thin bright border.
pub fn glass(c: &mut Canvas<'_>, p: &Palette, r: Rect, radius: i32, k: i32) {
    glass_over(c, p, r, radius, None, k);
}

/// [`glass`] over that part of `behind`, a picture of the whole canvas, instead of over what
/// is there now.
pub fn glass_over(
    c: &mut Canvas<'_>,
    p: &Palette,
    r: Rect,
    radius: i32,
    behind: Option<&[u32]>,
    k: i32,
) {
    // Light glass needs more tint and a stronger edge to be seen.
    let Color {
        r: tr,
        g: tg,
        b: tb,
    } = p.glass_tint;
    let dark = u32::from(tr) + u32::from(tg) + u32::from(tb) < 3 * 128;
    // The blur, the tint and the sheen are plain rectangles; what the round corners cut
    // off is put back afterwards, a part of a pixel where the edge crosses it.
    let rad = radius.min(r.w / 2).min(r.h / 2).max(0);
    let mut kept = Vec::new();
    for y in (0..rad).chain(r.h - rad..r.h) {
        for x in (0..rad).chain(r.w - rad..r.w) {
            let cover = round_cover(r.w, r.h, rad, x, y);
            if cover < 255
                && let Some(px) = c.get(r.x + x, r.y + y)
            {
                kept.push((r.x + x, r.y + y, px, 255 - cover));
            }
        }
    }
    if let Some(behind) = behind {
        c.copy_part(behind, r);
    }
    c.soft_blur(r, 7 * k, 2 * k);
    // High contrast: nearly solid, and no light across it.
    let (tint, shine) = match (p.is_high(), dark) {
        (true, _) => (240, 0),
        (false, true) => (118, 40),
        (false, false) => (138, 40),
    };
    c.fill_round_rect(r, 0, p.glass_tint, tint);
    let sheen = (r.h / 2).min(90 * k).max(1);
    for row in 0..sheen {
        let a = (shine * (sheen - row) / sheen) as u8;
        c.fill_round_rect(Rect::new(r.x, r.y + row, r.w, 1), 0, p.glass_edge, a);
    }
    for (x, y, px, part) in kept {
        c.blend(x, y, hex(px & 0x00ff_ffff), part);
    }
    if rad > 0 {
        outline(c, p, r, rad, if dark { 52 } else { 140 }, k);
    }
}

/// A thin bright border along the inside of a rounded rectangle, brighter at the top.
pub fn outline(c: &mut Canvas<'_>, p: &Palette, r: Rect, rad: i32, alpha: u8, k: i32) {
    let rad = rad.min(r.w / 2).min(r.h / 2).max(k);
    // High contrast: the edge is a plain line all the way round.
    let (edge, alpha) = match p.is_high() {
        true => (p.line, 255),
        false => (p.glass_edge, alpha),
    };
    // Light falls from above: the top gets half as much again and it fades down the corner.
    let light = |y: i32| {
        let extra = i32::from(alpha) * (rad - y).max(0) / (2 * rad);
        (i32::from(alpha) + extra).min(255) as u8
    };
    for y in 0..r.h {
        let a = light(y);
        if y < k || y >= r.h - k {
            let line = Rect::new(r.x + rad, r.y + y, r.w - 2 * rad, 1);
            c.fill_round_rect(line, 0, edge, a);
        }
        let corner = y < rad || y >= r.h - rad;
        for x in 0..if corner { rad } else { k } {
            let outer = round_cover(r.w, r.h, rad, x, y);
            let inside = (x - k, y - k);
            let within = inside.0 >= 0 && inside.1 >= 0 && inside.1 < r.h - 2 * k;
            let inner = if within {
                round_cover(r.w - 2 * k, r.h - 2 * k, rad - k, inside.0, inside.1)
            } else {
                0
            };
            let part = u32::from(outer.saturating_sub(inner)) * u32::from(a) / 255;
            if part > 0 {
                c.blend(r.x + x, r.y + y, edge, part as u8);
                c.blend(r.x + r.w - 1 - x, r.y + y, edge, part as u8);
            }
        }
    }
}

/// In high contrast a fill alone does not say what is chosen: an edge in the signal
/// colour is drawn just inside `r`. Nothing in the ordinary appearances.
pub fn chosen(c: &mut Canvas<'_>, p: &Palette, r: Rect, radius: i32, k: i32) {
    if p.is_high() {
        let d = 4 * k;
        let inside = Rect::new(r.x + d, r.y + d, r.w - 2 * d, r.h - 2 * d);
        ring(c, p, inside, (radius - d).max(0), k);
    }
}

/// A thin dividing line: faint glass, or the full line colour in high contrast.
pub fn hair(c: &mut Canvas<'_>, p: &Palette, r: Rect, alpha: u8) {
    let (ink, alpha) = match p.is_high() {
        true => (p.line, 255),
        false => (p.glass_edge, alpha),
    };
    c.fill_round_rect(r, 0, ink, alpha);
}

/// A ring around what the keyboard is on.
pub fn ring(c: &mut Canvas<'_>, p: &Palette, r: Rect, radius: i32, k: i32) {
    let d = 4 * k;
    let around = Rect::new(r.x - d, r.y - d, r.w + 2 * d, r.h + 2 * d);
    let (w, h) = (around.w, around.h);
    for y in 0..h {
        for x in 0..w {
            let t = 2 * k;
            let within = x >= t && y >= t && x < w - t && y < h - t;
            let inner = if within {
                round_cover(w - 2 * t, h - 2 * t, radius + d - t, x - t, y - t)
            } else {
                0
            };
            let part = round_cover(w, h, radius + d, x, y).saturating_sub(inner);
            if part > 0 {
                c.blend(around.x + x, around.y + y, p.signal, part);
            }
        }
    }
}

/// The chrome line under the top bar: bright in the middle, gone at the ends.
pub fn chrome_line(c: &mut Canvas<'_>, p: &Palette, y: i32, k: i32) {
    let w = c.width();
    for x in 0..w {
        // 0 at the ends, 1000 in the middle.
        let t = 1000 - ((x * 2 - w).abs() * 1000 / w.max(1));
        // Never more than an eighth: it marks the edge and does not compete with it.
        let a = (t * 32 / 720).clamp(0, 32) as u8;
        for row in 0..2 * k {
            c.blend(x, y + row, p.chrome, a);
        }
    }
}

/// How much of pixel (`x`, `y`) lies inside a `w`×`h` rectangle with round corners.
pub fn round_cover(w: i32, h: i32, radius: i32, x: i32, y: i32) -> u8 {
    // Distances into the corner square, from its centre, in half pixels.
    let past = |v: i32, side: i32| {
        let v = 2 * v + 1;
        (2 * radius - v).max(v - 2 * (side - radius)).max(0)
    };
    let (dx, dy) = (i64::from(past(x, w)), i64::from(past(y, h)));
    if dx == 0 || dy == 0 {
        return 255;
    }
    // 128 units to a half pixel; full cover half a pixel inside the edge.
    let d = zelqa_gfx::isqrt((dx * dx + dy * dy) * 128 * 128) as i32;
    (radius * 256 + 128 - d).clamp(0, 255) as u8
}

/// A metal button face, and the colour to draw on it. In the dark theme a face is dark
/// titanium and turns to bright chrome when `lit`; in the light theme it is the other way
/// round, so that what is on always stands out.
pub fn metal(c: &mut Canvas<'_>, p: &Palette, r: Rect, radius: i32, lit: bool, k: i32) -> Color {
    let light_theme = p.text.g < 128;
    let bright = lit != light_theme;
    shadow(
        c,
        p,
        r,
        radius,
        (3 * k, 6 * k),
        if light_theme { 60 } else { 90 },
    );
    let stops = if bright { &SATIN } else { &TITANIUM };
    for y in 0..r.h {
        let t = y * 1000 / (r.h - 1).max(1);
        let i = stops.iter().rposition(|s| s.0 <= t).unwrap_or(0);
        let (a, b) = (stops[i], stops[(i + 1).min(stops.len() - 1)]);
        let part = (t - a.0) * 255 / (b.0 - a.0).max(1);
        let colour = hex(zelqa_gfx::mix(a.1, b.1, part as u8));
        for x in 0..r.w {
            c.blend(
                r.x + x,
                r.y + y,
                colour,
                round_cover(r.w, r.h, radius, x, y),
            );
        }
    }
    outline(c, p, r, radius, if bright { 200 } else { 70 }, k);
    if bright { INK_DARK } else { INK_LIGHT }
}

/// A switch: a white knob in a track that is honey gold when it is on and grey when it is
/// off, the same in both appearances.
pub fn switch(c: &mut Canvas<'_>, p: &Palette, r: Rect, on: bool, k: i32) {
    let round = r.h / 2;
    shadow(c, p, r, round, (2 * k, 4 * k), 60);
    let track = if on { p.signal } else { hex(0x0074_7d86) };
    c.fill_round_rect(r, round, track, 255);
    outline(c, p, r, round, 60, k);
    let side = r.h - 6 * k;
    let x = if on {
        r.x + r.w - side - 3 * k
    } else {
        r.x + 3 * k
    };
    let knob = Rect::new(x, r.y + 3 * k, side, side);
    // High contrast: the knob stands clear of the colour it lies on.
    let fill = match p.is_high() && on {
        true => p.on_signal,
        false => hex(0x00f7_f9fb),
    };
    c.fill_round_rect(knob, side / 2, fill, 255);
}

/// A panel inside a window that groups what belongs together.
pub fn card(c: &mut Canvas<'_>, p: &Palette, r: Rect, k: i32) {
    c.fill_round_rect(r, 12 * k, p.surface_raised, 120);
    outline(c, p, r, 12 * k, 28, k);
}

/// The part of a window under its title bar: darker (or lighter) than the glass around
/// it, so that text is easy to read whatever the wallpaper is.
pub fn well(c: &mut Canvas<'_>, p: &Palette, r: Rect, radius: i32) {
    for y in 0..r.h {
        // Only the lower corners are round.
        let row = y.max(r.h / 2);
        let cut = (0..radius)
            .take_while(|&x| round_cover(r.w, r.h, radius, x, row) < 128)
            .count() as i32;
        let line = Rect::new(r.x + cut, r.y + y, r.w - 2 * cut, 1);
        c.fill_round_rect(line, 0, p.surface, if p.is_high() { 255 } else { 215 });
    }
}

/// Steps the desktop back behind a panel that has the keyboard: what is under it stays
/// visible and clearly out of the way.
pub fn dim(c: &mut Canvas<'_>, p: &Palette, r: Rect) {
    c.fill_round_rect(r, 0, p.shadow, 96);
}

/// The glass a panel over the desktop is drawn on: tinted enough to read on whatever
/// is behind it.
pub fn overlay(c: &mut Canvas<'_>, p: &Palette, r: Rect, k: i32) {
    let round = 18 * k;
    shadow(c, p, r, round, (14 * k, 28 * k), 170);
    glass(c, p, r, round, k);
    c.fill_round_rect(r, round, p.surface_raised, 150);
    outline(c, p, r, round, 60, k);
}

/// The pictures a user can have, 96x96 RGB each. Made by `assets/avatars/build.py`.
const FACE_PICTURES: &[u8] = include_bytes!("../../../assets/avatars/zelqa-avatars-96.rgb");
const _: () = assert!(FACE_PICTURES.len() == FACES * 96 * 96 * 3);

/// How many such pictures there are.
pub const FACES: usize = 6;

/// Draws user picture `number`, from 0, as a circle filling `r`.
pub fn portrait(c: &mut Canvas<'_>, number: usize, r: Rect) {
    for y in 0..r.h {
        for x in 0..r.w {
            let cover = round_cover(r.w, r.h, r.w / 2, x, y);
            if cover == 0 {
                continue;
            }
            // The mean of the source pixels under this one. The pictures have a light
            // rim of their own outside the circle, which is left out.
            const RIM: usize = 3;
            let span = |v: i32, side: i32| {
                let across = 96 - 2 * RIM;
                let from = v as usize * across / side as usize;
                RIM + from..RIM + ((v + 1) as usize * across / side as usize).max(from + 1)
            };
            let (mut sum, mut n) = ([0u32; 3], 0);
            for sy in span(y, r.h) {
                for sx in span(x, r.w) {
                    let at = ((number * 96 + sy) * 96 + sx) * 3;
                    if let Some(pixel) = FACE_PICTURES.get(at..at + 3) {
                        for (total, &part) in sum.iter_mut().zip(pixel) {
                            *total += u32::from(part);
                        }
                        n += 1;
                    }
                }
            }
            if n > 0 {
                let [red, green, blue] = sum.map(|total| (total / n) as u8);
                c.blend(r.x + x, r.y + y, Color::rgb(red, green, blue), cover);
            }
        }
    }
}

/// The sign of a radio network: a dot and three waves over it, of which the `lit`
/// innermost are in full colour.
pub fn waves(c: &mut Canvas<'_>, r: Rect, lit: u8, (ink, rest): (Color, Color)) {
    /// Points along a quarter of a circle, upwards, in thousandths of its radius.
    const ARC: [(i32, i32); 9] = [
        (-707, 707),
        (-556, 831),
        (-383, 924),
        (-195, 981),
        (0, 1000),
        (195, 981),
        (383, 924),
        (556, 831),
        (707, 707),
    ];
    /// Each wave's radius in hundredths of the side.
    const WAVES: [i32; 3] = [26, 48, 70];
    let side = r.w.min(r.h) * FP;
    let (x, y) = (
        r.x * FP + r.w * FP / 2,
        r.y * FP + r.h * FP / 2 + side * 34 / 100,
    );
    let shade = |on: bool| if on { (ink, 255) } else { (rest, 50) };
    // A line without length is a round dot.
    let (colour, alpha) = shade(lit > 0);
    c.stroke(&[(x, y), (x + 1, y)], side * 17 / 100, colour, alpha);
    for (radius, number) in WAVES.into_iter().zip(1u8..) {
        let radius = side / 100 * radius;
        let points = ARC.map(|(dx, dy)| (x + dx * radius / 1000, y - dy * radius / 1000));
        let (colour, alpha) = shade(lit > number);
        c.stroke(&points, side * 10 / 100, colour, alpha);
    }
}
