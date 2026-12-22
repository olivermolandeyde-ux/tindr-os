// SPDX-License-Identifier: Apache-2.0
//! The desktop's surfaces, after the owner's reference
//! `design/reference/zelqa-os-elfanto.html` (D54): chrome metal, smoked glass
//! with blur and shadow, over the owner's wallpaper of metal mountains.
//!
//! Everything is integer drawing, so host and both guest architectures give the
//! same pixels.

use alloc::vec;
use alloc::vec::Vec;
use zelqa_design::Color;
use zelqa_gfx::vector::Path;
use zelqa_gfx::{Canvas, FP, Rect};

use crate::AppId;

const fn hex(v: u32) -> Color {
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Fills a rounded rectangle with a top-to-bottom gradient (stops in
/// thousandths). Row by row, which is many times faster than a vector fill.
fn fill_round_gradient(c: &mut Canvas<'_>, r: Rect, rad: i32, stops: &[(u16, u32)], alpha: u8) {
    let rad = rad.min(r.w / 2).min(r.h / 2).max(0);
    let mut segment = 0;
    for row in 0..r.h {
        let at = (row * 1000 / r.h.max(1)) as u16;
        while segment + 2 < stops.len() && at > stops[segment + 1].0 {
            segment += 1;
        }
        let ((a0, c0), (a1, c1)) = (stops[segment], stops[segment + 1]);
        let t = u32::from(at.clamp(a0, a1) - a0) * 256 / u32::from((a1 - a0).max(1));
        let channel = |shift: u32| {
            let (x, y) = ((c0 >> shift) & 0xff, (c1 >> shift) & 0xff);
            (x * (256 - t) + y * t) >> 8
        };
        let color = hex(channel(16) << 16 | channel(8) << 8 | channel(0));
        let from_edge = row.min(r.h - 1 - row);
        if from_edge < rad {
            // Rows through the corners: each end is anti-aliased by distance.
            let dy = 2 * (rad - from_edge) - 1;
            let mut inset = rad;
            for x in 0..rad {
                let dx = 2 * (rad - x) - 1;
                let d = zelqa_gfx::isqrt(i64::from(dx * dx + dy * dy) * 65536) as i32;
                // Coverage in 1/512 pixel: how far inside the circle.
                let cover = (rad * 512 - d + 256).clamp(0, 512);
                if cover >= 512 {
                    inset = x;
                    break;
                }
                let a = (cover * i32::from(alpha) / 512) as u8;
                c.blend(r.x + x, r.y + row, color, a);
                c.blend(r.x + r.w - 1 - x, r.y + row, color, a);
            }
            let line = Rect::new(r.x + inset, r.y + row, r.w - 2 * inset, 1);
            c.fill_round_rect(line, 0, color, alpha);
        } else {
            c.fill_round_rect(Rect::new(r.x, r.y + row, r.w, 1), 0, color, alpha);
        }
    }
}

/// A rectangle with rounded corners.
pub fn round_path(r: Rect, radius: i32) -> Path {
    let rad = radius.min(r.w / 2).min(r.h / 2).max(0) * FP;
    let (x0, y0) = (r.x * FP, r.y * FP);
    let (x1, y1) = ((r.x + r.w) * FP, (r.y + r.h) * FP);
    let mut p = Path::new();
    p.move_to(x0 + rad, y0)
        .line_to(x1 - rad, y0)
        .quad_to(x1, y0, x1, y0 + rad)
        .line_to(x1, y1 - rad)
        .quad_to(x1, y1, x1 - rad, y1)
        .line_to(x0 + rad, y1)
        .quad_to(x0, y1, x0, y1 - rad)
        .line_to(x0, y0 + rad)
        .quad_to(x0, y0, x0 + rad, y0)
        .close();
    p
}

/// A soft drop shadow under `r`: stacked rounded rectangles, each a little
/// larger and fainter, so it fades out without an edge.
pub fn shadow(c: &mut Canvas<'_>, r: Rect, radius: i32, drop: i32, blur: i32, alpha: u8) {
    const STEPS: i32 = 12;
    let layer = (u32::from(alpha) / STEPS as u32).max(1) as u8;
    for step in 0..STEPS {
        let grow = blur * (step + 1) / STEPS - blur / 2;
        let ring = Rect::new(
            r.x - grow,
            r.y - grow + drop,
            r.w + 2 * grow,
            r.h + 2 * grow,
        );
        c.fill_round_rect(ring, radius + grow.max(0), hex(0x000000), layer);
    }
}

/// Smoked glass: what is behind is blurred and tinted, with a light top edge
/// and a thin bright border.
pub fn glass(c: &mut Canvas<'_>, r: Rect, radius: i32, dark: bool, k: i32) {
    // Remember the pixels outside the rounded corners: the blur is a rectangle.
    let rad = radius.min(r.w / 2).min(r.h / 2).max(0);
    let corners = [
        (r.x, r.y, r.x + rad, r.y + rad),
        (r.x + r.w - rad, r.y, r.x + r.w - rad, r.y + rad),
        (r.x, r.y + r.h - rad, r.x + rad, r.y + r.h - rad),
        (
            r.x + r.w - rad,
            r.y + r.h - rad,
            r.x + r.w - rad,
            r.y + r.h - rad,
        ),
    ];
    let mut kept = Vec::new();
    for (x0, y0, cx, cy) in corners {
        for y in y0..y0 + rad {
            for x in x0..x0 + rad {
                let (dx, dy) = (x - cx, y - cy);
                if dx * dx + dy * dy > rad * rad
                    && let Some(px) = c.get(x, y)
                {
                    kept.push((x, y, px));
                }
            }
        }
    }
    let mut scratch = vec![0u32; zelqa_gfx::vector::blur_scratch_len(r)];
    c.blur(r, 11 * k, &mut scratch);
    for (x, y, px) in kept {
        c.blend(x, y, hex(px & 0x00ff_ffff), 255);
    }
    // Plain rectangle fills, not vector paths: windows are large.
    let tint = if dark { 0x181c22 } else { 0xf2f4f6 };
    c.fill_round_rect(r, rad, hex(tint), if dark { 128 } else { 176 });
    let sheen = (r.h / 2).min(90 * k).max(1);
    for row in 0..sheen {
        // Rows inside the corners stay clear of the rounded edge.
        let inset = if row < rad {
            let d = rad - row;
            rad - zelqa_gfx::isqrt(i64::from(rad * rad - d * d)) as i32
        } else {
            0
        };
        let a = (34 * (sheen - row) / sheen) as u8;
        let line = Rect::new(r.x + inset, r.y + row, r.w - 2 * inset, 1);
        c.fill_round_rect(line, 0, hex(0xffffff), a);
    }
    outline(c, r, rad, if dark { 52 } else { 140 }, k);
}

/// A thin white border along a rounded rectangle, with a brighter top edge.
fn outline(c: &mut Canvas<'_>, r: Rect, rad: i32, alpha: u8, k: i32) {
    let white = hex(0xffffff);
    let straight = r.w - 2 * rad;
    c.fill_round_rect(Rect::new(r.x + rad, r.y, straight, k), 0, white, alpha);
    c.fill_round_rect(Rect::new(r.x + rad, r.y + k, straight, k), 0, white, 40);
    c.fill_round_rect(
        Rect::new(r.x + rad, r.y + r.h - k, straight, k),
        0,
        white,
        alpha,
    );
    let side = r.h - 2 * rad;
    c.fill_round_rect(Rect::new(r.x, r.y + rad, k, side), 0, white, alpha);
    c.fill_round_rect(
        Rect::new(r.x + r.w - k, r.y + rad, k, side),
        0,
        white,
        alpha,
    );
    for dy in 0..rad {
        for dx in 0..rad {
            // Distance from the corner's centre to this pixel's centre, doubled.
            let (ex, ey) = (2 * (rad - dx) - 1, 2 * (rad - dy) - 1);
            let d = zelqa_gfx::isqrt(i64::from(ex * ex + ey * ey)) as i32;
            if d <= 2 * rad && d > 2 * (rad - k) {
                for (x, y) in [
                    (r.x + dx, r.y + dy),
                    (r.x + r.w - 1 - dx, r.y + dy),
                    (r.x + dx, r.y + r.h - 1 - dy),
                    (r.x + r.w - 1 - dx, r.y + r.h - 1 - dy),
                ] {
                    c.blend(x, y, white, alpha);
                }
            }
        }
    }
}

/// The chrome line under the top bar: bright in the middle, gone at the ends.
pub fn chrome_line(c: &mut Canvas<'_>, y: i32, k: i32) {
    let w = c.width();
    for x in 0..w {
        // 0 at the ends, 1000 in the middle.
        let t = 1000 - ((x * 2 - w).abs() * 1000 / w.max(1));
        let a = (t * 255 / 720).clamp(0, 255) as u8;
        for row in 0..2 * k {
            c.blend(x, y + row, hex(0xdfe7ee), a);
        }
    }
}

/// A raised chrome button face with rounded corners.
pub fn metal(c: &mut Canvas<'_>, r: Rect, radius: i32, lit: bool, k: i32) {
    shadow(c, r, radius, 4 * k, 8 * k, 110);
    let stops: &[(u16, u32)] = if lit {
        &[
            (0, 0xf7fafc),
            (260, 0xc6cfd8),
            (470, 0x8996a3),
            (510, 0x3a444e),
            (680, 0x7e8a97),
            (1000, 0xe2e9ef),
        ]
    } else {
        &[
            (0, 0xb4bdc7),
            (300, 0x76828e),
            (490, 0x454e58),
            (520, 0x11161b),
            (720, 0x566170),
            (1000, 0x9ca7b3),
        ]
    };
    fill_round_gradient(c, r, radius, stops, 255);
    outline(c, r, radius, 110, k);
}

/// The app's own symbol, drawn inside `r` on a 24-unit grid.
pub fn icon(c: &mut Canvas<'_>, app: AppId, r: Rect, color: Color) {
    let side = r.w.min(r.h) * FP;
    let ox = r.x * FP + (r.w * FP - side) / 2;
    let oy = r.y * FP + (r.h * FP - side) / 2;
    let u = |v: i32| v * side / 24;
    let line = (side / 14).max(FP);
    let poly = |pts: &[(i32, i32)], close: bool| {
        let mut p = Path::new();
        for (i, &(x, y)) in pts.iter().enumerate() {
            if i == 0 {
                p.move_to(ox + u(x), oy + u(y));
            } else {
                p.line_to(ox + u(x), oy + u(y));
            }
        }
        if close {
            p.close();
        }
        p
    };
    let ring = |cx: i32, cy: i32, rad: i32| {
        let (cx, cy, r) = (ox + u(cx), oy + u(cy), u(rad));
        let mut p = Path::new();
        p.move_to(cx + r, cy)
            .quad_to(cx + r, cy + r, cx, cy + r)
            .quad_to(cx - r, cy + r, cx - r, cy)
            .quad_to(cx - r, cy - r, cx, cy - r)
            .quad_to(cx + r, cy - r, cx + r, cy)
            .close();
        p
    };
    let mut draw = |p: &Path| c.stroke_path(p, line, color, 255);
    match app {
        AppId::Files => draw(&poly(
            &[(2, 5), (9, 5), (11, 8), (22, 8), (22, 20), (2, 20)],
            true,
        )),
        AppId::Terminal => {
            draw(&poly(&[(4, 6), (11, 12), (4, 18)], false));
            draw(&poly(&[(13, 18), (20, 18)], false));
        }
        AppId::Editor => {
            draw(&poly(&[(5, 2), (15, 2), (20, 7), (20, 22), (5, 22)], true));
            draw(&poly(&[(8, 10), (17, 10)], false));
            draw(&poly(&[(8, 14), (17, 14)], false));
            draw(&poly(&[(8, 18), (13, 18)], false));
        }
        AppId::Images => {
            draw(&poly(&[(2, 4), (22, 4), (22, 20), (2, 20)], true));
            draw(&poly(
                &[(3, 18), (9, 11), (13, 15), (16, 12), (21, 17)],
                false,
            ));
            draw(&ring(16, 9, 2));
        }
        AppId::Monitor => draw(&poly(
            &[(2, 13), (7, 13), (10, 5), (14, 19), (17, 13), (22, 13)],
            false,
        )),
        AppId::Calculator => {
            draw(&poly(&[(5, 2), (19, 2), (19, 22), (5, 22)], true));
            draw(&poly(&[(8, 6), (16, 6)], false));
            for y in [12, 17] {
                for x in [9, 12, 15] {
                    draw(&ring(x, y, 1));
                }
            }
        }
        AppId::Settings => {
            draw(&ring(12, 12, 4));
            draw(&ring(12, 12, 8));
            for (a, b) in [
                ((12, 1), (12, 4)),
                ((12, 20), (12, 23)),
                ((1, 12), (4, 12)),
                ((20, 12), (23, 12)),
                ((4, 4), (6, 6)),
                ((18, 18), (20, 20)),
                ((20, 4), (18, 6)),
                ((4, 20), (6, 18)),
            ] {
                draw(&poly(&[a, b], false));
            }
        }
        AppId::Browser => {
            draw(&ring(12, 12, 10));
            draw(&poly(&[(2, 12), (22, 12)], false));
            draw(&poly(&[(12, 2), (8, 7), (8, 17), (12, 22)], false));
            draw(&poly(&[(12, 2), (16, 7), (16, 17), (12, 22)], false));
        }
    }
}

/// The owner's wallpaper (`docs/third-party.md`).
const WALLPAPER: &[u8] = include_bytes!("../../../assets/wallpaper/zelqa-gull.jpg");

/// The wallpaper scaled to cover `width`×`height`, as XRGB pixels. Decoding is
/// slow next to copying, so a caller that draws often keeps the result.
pub fn wallpaper_pixels(width: u32, height: u32) -> Vec<u32> {
    let mut out = vec![0x0010_1418u32; width as usize * height as usize];
    let Ok(img) = zelqa_jpeg::decode(WALLPAPER) else {
        return out;
    };
    let (iw, ih) = (u64::from(img.width), u64::from(img.height));
    if iw < 2 || ih < 2 || width == 0 || height == 0 {
        return out;
    }
    // Source pixels per screen pixel in 16.16: the smaller step covers both sides.
    let step = ((iw << 16) / u64::from(width)).min((ih << 16) / u64::from(height));
    let left = ((iw << 16) - step * u64::from(width)) / 2;
    let top = ((ih << 16) - step * u64::from(height)) / 2;
    for (y, row) in out.chunks_mut(width as usize).enumerate() {
        let sy = top + y as u64 * step;
        let y0 = (sy >> 16).min(ih - 2);
        let fy = ((sy >> 8) & 0xff) as u32;
        for (x, pixel) in row.iter_mut().enumerate() {
            let sx = left + x as u64 * step;
            let x0 = (sx >> 16).min(iw - 2);
            let fx = ((sx >> 8) & 0xff) as u32;
            let at = (y0 * iw + x0) as usize;
            let below = at + iw as usize;
            // Bilinear between the four nearest source pixels.
            let mix = |a: u8, b: u8, c: u8, d: u8| {
                let top = u32::from(a) * (256 - fx) + u32::from(b) * fx;
                let bottom = u32::from(c) * (256 - fx) + u32::from(d) * fx;
                (top * (256 - fy) + bottom * fy) >> 16
            };
            let [a, b, c, d] = [
                img.pixels[at],
                img.pixels[at + 1],
                img.pixels[below],
                img.pixels[below + 1],
            ];
            *pixel = mix(a.r, b.r, c.r, d.r) << 16
                | mix(a.g, b.g, c.g, d.g) << 8
                | mix(a.b, b.b, c.b, d.b);
        }
    }
    out
}

/// Fills the whole canvas with the wallpaper.
pub fn wallpaper(c: &mut Canvas<'_>) {
    let (w, h) = (c.width(), c.height());
    let pixels = wallpaper_pixels(w as u32, h as u32);
    c.copy_from(&pixels);
}

/// The owner's mark (`docs/third-party.md`), with transparency.
const MARK: &[u8] = include_bytes!("../../../assets/brand/zelqa-mark-128.png");

/// Draws the ZELQA mark scaled into the square `side`×`side` at (`x`, `y`).
pub fn mark(c: &mut Canvas<'_>, x: i32, y: i32, side: i32) {
    let Ok(img) = zelqa_png::decode(MARK) else {
        return;
    };
    let (iw, ih) = (img.width(), img.height());
    let side = side.max(1) as u32;
    for ty in 0..side {
        for tx in 0..side {
            // Average the source pixels under this one, weighted by alpha.
            let (x0, x1) = (
                tx * iw / side,
                ((tx + 1) * iw / side).max(tx * iw / side + 1),
            );
            let (y0, y1) = (
                ty * ih / side,
                ((ty + 1) * ih / side).max(ty * ih / side + 1),
            );
            let (mut r, mut g, mut b, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let Some(p) = img.pixel(sx, sy) else {
                        continue;
                    };
                    let pa = u32::from(p.a);
                    r += u32::from(p.r) * pa;
                    g += u32::from(p.g) * pa;
                    b += u32::from(p.b) * pa;
                    a += pa;
                    n += 1;
                }
            }
            if a == 0 {
                continue;
            }
            let colour = Color::rgb((r / a) as u8, (g / a) as u8, (b / a) as u8);
            c.blend(x + tx as i32, y + ty as i32, colour, (a / n) as u8);
        }
    }
}
