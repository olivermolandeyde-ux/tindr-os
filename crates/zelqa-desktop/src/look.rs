// SPDX-License-Identifier: Apache-2.0
//! The desktop's surfaces, after the owner's reference
//! `design/reference/zelqa-os-elfanto.html` (D54): chrome metal, smoked glass
//! with blur and shadow, over the owner's wallpaper of metal mountains.
//!
//! Everything is integer drawing, so host and both guest architectures give the
//! same pixels.

use alloc::vec;
use alloc::vec::Vec;
use zelqa_design::{Color, Palette};
use zelqa_gfx::{Canvas, Rect};

use crate::AppId;

const fn hex(v: u32) -> Color {
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// A soft drop shadow under `r`: stacked rounded rectangles, each a little
/// larger and fainter, so it fades out without an edge.
pub fn shadow(
    c: &mut Canvas<'_>,
    p: &Palette,
    r: Rect,
    radius: i32,
    (drop, blur): (i32, i32),
    alpha: u8,
) {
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
        c.fill_round_rect(ring, radius + grow.max(0), p.shadow, layer);
    }
}

/// Smoked glass: what is behind is blurred and tinted, with a light top edge
/// and a thin bright border.
pub fn glass(c: &mut Canvas<'_>, p: &Palette, r: Rect, radius: i32, k: i32) {
    // Light glass needs more tint and a stronger edge to be seen.
    let Color {
        r: tr,
        g: tg,
        b: tb,
    } = p.glass_tint;
    let dark = u32::from(tr) + u32::from(tg) + u32::from(tb) < 3 * 128;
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
    c.fill_round_rect(r, rad, p.glass_tint, if dark { 128 } else { 176 });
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
        c.fill_round_rect(line, 0, p.glass_edge, a);
    }
    outline(c, p, r, rad, if dark { 52 } else { 140 }, k);
}

/// A thin white border along a rounded rectangle, with a brighter top edge.
fn outline(c: &mut Canvas<'_>, p: &Palette, r: Rect, rad: i32, alpha: u8, k: i32) {
    let white = p.glass_edge;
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
pub fn chrome_line(c: &mut Canvas<'_>, p: &Palette, y: i32, k: i32) {
    let w = c.width();
    for x in 0..w {
        // 0 at the ends, 1000 in the middle.
        let t = 1000 - ((x * 2 - w).abs() * 1000 / w.max(1));
        let a = (t * 255 / 720).clamp(0, 255) as u8;
        for row in 0..2 * k {
            c.blend(x, y + row, p.chrome, a);
        }
    }
}

/// The owner's icons (`docs/third-party.md`): a row of 64×64 RGBA sprites.
const ICONS: &[u8] = include_bytes!("../../../assets/icons/zelqa-desktop-icons.rgba");
const ICON_SIDE: u32 = 64;
const ICON_COUNT: u32 = 18;

/// A picture on the icon sheet, in sheet order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Folder,
    Terminal,
    Document,
    Picture,
    Monitor,
    Calculator,
    Gear,
    Globe,
    Minimize,
    Maximize,
    Close,
    Pointer,
    Trash,
    Home,
    Search,
    Power,
    FileImage,
    FileText,
}

impl From<AppId> for Glyph {
    fn from(app: AppId) -> Self {
        match app {
            AppId::Files => Glyph::Folder,
            AppId::Terminal => Glyph::Terminal,
            AppId::Editor => Glyph::Document,
            AppId::Images => Glyph::Picture,
            AppId::Monitor => Glyph::Monitor,
            AppId::Calculator => Glyph::Calculator,
            AppId::Settings => Glyph::Gear,
            AppId::Browser => Glyph::Globe,
        }
    }
}

/// Draws a `source`×`source` RGBA picture, `pitch` bytes per row, scaled into
/// the square `side`×`side` at (`x`, `y`).
fn sprite(
    c: &mut Canvas<'_>,
    data: &[u8],
    pitch: usize,
    source: u32,
    (x, y, side): (i32, i32, i32),
) {
    let side = side.max(1) as u32;
    for ty in 0..side {
        for tx in 0..side {
            // The exact square of source under this pixel, in units of 1/`side` of a
            // source pixel: edge pixels count by how much of them it covers. Whole
            // pixels only would make thin rims uneven when shrinking.
            let (left, right) = (tx * source, (tx + 1) * source);
            let (top, bottom) = (ty * source, (ty + 1) * source);
            let cover = |at: u32, from: u32, to: u32| {
                u64::from(((at + 1) * side).min(to) - (at * side).max(from))
            };
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for sy in top / side..bottom.div_ceil(side) {
                for sx in left / side..right.div_ceil(side) {
                    let at = sy as usize * pitch + sx as usize * 4;
                    let Some(&[pr, pg, pb, pa]) = data.get(at..at + 4) else {
                        continue;
                    };
                    let part = cover(sx, left, right) * cover(sy, top, bottom);
                    let weight = u64::from(pa) * part;
                    r += u64::from(pr) * weight;
                    g += u64::from(pg) * weight;
                    b += u64::from(pb) * weight;
                    a += weight;
                    n += part;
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

/// Draws an icon centred in `r`.
pub fn icon(c: &mut Canvas<'_>, glyph: impl Into<Glyph>, r: Rect) {
    let side = r.w.min(r.h);
    let index = glyph.into() as usize;
    let pitch = (ICON_COUNT * ICON_SIDE) as usize * 4;
    let Some(data) = ICONS.get(index * ICON_SIDE as usize * 4..) else {
        return;
    };
    let at = (r.x + (r.w - side) / 2, r.y + (r.h - side) / 2, side);
    sprite(c, data, pitch, ICON_SIDE, at);
}

/// The owner's window buttons (`docs/third-party.md`): minimise, maximise and
/// close, 64×64 RGBA each, side by side.
const BUTTONS: &[u8] = include_bytes!("../../../assets/icons/zelqa-window-buttons.rgba");

/// Draws window button `slot` (0 minimise, 1 maximise, 2 close) centred in `r`.
pub fn window_button(c: &mut Canvas<'_>, slot: usize, r: Rect) {
    let side = r.w.min(r.h);
    let Some(data) = BUTTONS.get(slot * 64 * 4..) else {
        return;
    };
    let at = (r.x + (r.w - side) / 2, r.y + (r.h - side) / 2, side);
    sprite(c, data, 3 * 64 * 4, 64, at);
}

/// A dark glass slot that an app icon sits in.
pub fn slot(c: &mut Canvas<'_>, p: &Palette, r: Rect, radius: i32, lit: bool, k: i32) {
    shadow(c, p, r, radius, (4 * k, 8 * k), 100);
    c.fill_round_rect(r, radius, p.slot, if lit { 110 } else { 170 });
    if lit {
        c.fill_round_rect(r, radius, p.glass_edge, 90);
    }
    outline(c, p, r, radius, 90, k);
}

/// The owner's wallpapers (`docs/third-party.md`), as shown in Settings. The
/// first is the default.
pub const WALLPAPERS: [(&str, &[u8]); 5] = [
    (
        "Gull",
        include_bytes!("../../../assets/wallpaper/zelqa-gull.jpg"),
    ),
    (
        "Titan",
        include_bytes!("../../../assets/wallpaper/zelqa-titan.jpg"),
    ),
    (
        "Honning",
        include_bytes!("../../../assets/wallpaper/zelqa-honning.jpg"),
    ),
    (
        "Fjell",
        include_bytes!("../../../assets/wallpaper/zelqa-fjell.jpg"),
    ),
    (
        "Krom",
        include_bytes!("../../../assets/wallpaper/zelqa-krom.jpg"),
    ),
];

/// Wallpaper `choice` scaled to cover `width`×`height`, as XRGB pixels. Decoding is
/// slow next to copying, so a caller that draws often keeps the result.
pub fn wallpaper_pixels(choice: usize, width: u32, height: u32) -> Vec<u32> {
    let mut out = vec![0x0010_1418u32; width as usize * height as usize];
    let Ok(img) = zelqa_jpeg::decode(WALLPAPERS[choice % WALLPAPERS.len()].1) else {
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

/// Fills the whole canvas with wallpaper `choice`.
pub fn wallpaper(c: &mut Canvas<'_>, choice: usize) {
    let (w, h) = (c.width(), c.height());
    let pixels = wallpaper_pixels(choice, w as u32, h as u32);
    c.copy_from(&pixels);
}
