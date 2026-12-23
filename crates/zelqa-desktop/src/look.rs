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

use crate::{AppId, draw_text, text_w};

const fn hex(v: u32) -> Color {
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
pub(crate) fn glass_over(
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
    c.fill_round_rect(r, 0, p.glass_tint, if dark { 118 } else { 138 });
    let sheen = (r.h / 2).min(90 * k).max(1);
    for row in 0..sheen {
        let a = (40 * (sheen - row) / sheen) as u8;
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
fn outline(c: &mut Canvas<'_>, p: &Palette, r: Rect, rad: i32, alpha: u8, k: i32) {
    let rad = rad.min(r.w / 2).min(r.h / 2).max(k);
    // Light falls from above: the top gets half as much again and it fades down the corner.
    let light = |y: i32| {
        let extra = i32::from(alpha) * (rad - y).max(0) / (2 * rad);
        (i32::from(alpha) + extra).min(255) as u8
    };
    for y in 0..r.h {
        let a = light(y);
        if y < k || y >= r.h - k {
            let line = Rect::new(r.x + rad, r.y + y, r.w - 2 * rad, 1);
            c.fill_round_rect(line, 0, p.glass_edge, a);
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
                c.blend(r.x + x, r.y + y, p.glass_edge, part as u8);
                c.blend(r.x + r.w - 1 - x, r.y + y, p.glass_edge, part as u8);
            }
        }
    }
}

/// A ring around what the keyboard is on.
pub(crate) fn ring(c: &mut Canvas<'_>, p: &Palette, r: Rect, radius: i32, k: i32) {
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
                c.blend(around.x + x, around.y + y, p.accent_strong, part);
            }
        }
    }
}

/// Wallpaper `choice` as a small picture in a thin frame, with a ring when it is in use.
pub(crate) fn picture(c: &mut Canvas<'_>, p: &Palette, choice: usize, r: Rect, on: bool, k: i32) {
    let round = 7 * k;
    thumbnail(c, choice, r, round);
    outline(c, p, r, round, 90, k);
    if on {
        // Two pixels in, so the space to the next picture stays the same.
        let inside = Rect::new(r.x + 2 * k, r.y + 2 * k, r.w - 4 * k, r.h - 4 * k);
        ring(c, p, inside, round - 2 * k, k);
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

/// The owner's older icons (`docs/third-party.md`): a row of 64×64 RGBA sprites. Those that
/// are apps or files now come from [`TILES`].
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

/// The owner's app icons (`docs/third-party.md`), 128×128 RGBA each, side by side. Made by
/// `assets/icons/apps/build.py`.
const TILES: &[u8] = include_bytes!("../../../assets/icons/zelqa-apps.rgba");
const TILE_SIDE: usize = 128;
const TILE_COUNT: usize = 9;
const _: () = assert!(TILES.len() == TILE_COUNT * TILE_SIDE * TILE_SIDE * 4);

impl Glyph {
    /// Its place among the app icons, if it is one.
    fn tile(self) -> Option<usize> {
        Some(match self {
            Glyph::Folder => 0,
            Glyph::Terminal => 1,
            Glyph::Document => 2,
            Glyph::Picture | Glyph::FileImage => 3,
            Glyph::Monitor => 4,
            Glyph::Calculator => 5,
            Glyph::Gear => 6,
            Glyph::Globe => 7,
            Glyph::FileText => 8,
            _ => return None,
        })
    }
}

/// An app's icon, which fills `r`, and its shadow.
pub(crate) fn app_icon(c: &mut Canvas<'_>, p: &Palette, app: AppId, r: Rect, k: i32) {
    shadow(c, p, r, r.w * 9 / 40, (3 * k, 7 * k), 90);
    icon(c, app, r);
}

/// Draws an icon centred in `r`.
pub fn icon(c: &mut Canvas<'_>, glyph: impl Into<Glyph>, r: Rect) {
    let side = r.w.min(r.h);
    let glyph = glyph.into();
    if let Some(tile) = glyph.tile() {
        let at = (r.x + (r.w - side) / 2, r.y + (r.h - side) / 2, side);
        let row = TILE_COUNT * TILE_SIDE * 4;
        sprite(c, &TILES[tile * TILE_SIDE * 4..], row, TILE_SIDE as u32, at);
        return;
    }
    let index = glyph as usize;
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

/// Small pictures of [`WALLPAPERS`], in the same order: decoding five full
/// photographs to draw Settings would take far too long.
const THUMBS: &[u8] = include_bytes!("../../../assets/wallpaper/zelqa-thumbs-112x70.rgb");
pub(crate) const THUMB_W: usize = 112;
pub(crate) const THUMB_H: usize = 70;

/// Pixel (`x`, `y`) of thumbnail `choice`.
pub(crate) fn thumb_pixel(choice: usize, x: usize, y: usize) -> Color {
    let at = ((choice * THUMB_H + y) * THUMB_W + x) * 3;
    match THUMBS.get(at..at + 3) {
        Some(&[r, g, b]) => Color::rgb(r, g, b),
        _ => Color::rgb(0, 0, 0),
    }
}

/// Draws wallpaper `choice` small, with round corners.
pub(crate) fn thumbnail(c: &mut Canvas<'_>, choice: usize, r: Rect, radius: i32) {
    for y in 0..r.h {
        for x in 0..r.w {
            let cover = round_cover(r.w, r.h, radius, x, y);
            if cover == 0 {
                continue;
            }
            // The mean of the source pixels under this one.
            let span = |v: i32, side: i32, source: usize| {
                let from = v as usize * source / side as usize;
                let to = ((v + 1) as usize * source / side as usize).max(from + 1);
                from..to
            };
            let (mut sum, mut n) = ([0u32; 3], 0);
            for sy in span(y, r.h, THUMB_H) {
                for sx in span(x, r.w, THUMB_W) {
                    let p = thumb_pixel(choice, sx, sy);
                    for (s, v) in sum.iter_mut().zip([p.r, p.g, p.b]) {
                        *s += u32::from(v);
                    }
                    n += 1;
                }
            }
            let mean = sum.map(|s| (s / n) as u8);
            let colour = Color::rgb(mean[0], mean[1], mean[2]);
            c.blend(r.x + x, r.y + y, colour, cover);
        }
    }
}

/// How much of pixel (`x`, `y`) lies inside a `w`×`h` rectangle with round corners.
fn round_cover(w: i32, h: i32, radius: i32, x: i32, y: i32) -> u8 {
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

/// A metal button face, and the colour to draw on it. In the dark theme a face is dark
/// titanium and turns to bright chrome when `lit`; in the light theme it is the other way
/// round, so that what is on always stands out.
pub(crate) fn metal(
    c: &mut Canvas<'_>,
    p: &Palette,
    r: Rect,
    radius: i32,
    lit: bool,
    k: i32,
) -> Color {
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

/// A switch: a knob of chrome in a track that lights up when it is on.
pub(crate) fn switch(c: &mut Canvas<'_>, p: &Palette, r: Rect, on: bool, k: i32) {
    let ink = metal(c, p, r, r.h / 2, on, k);
    let side = r.h - 6 * k;
    let x = if on {
        r.x + r.w - side - 3 * k
    } else {
        r.x + 3 * k
    };
    // The knob is dimmer when the switch is off.
    let knob = Rect::new(x, r.y + 3 * k, side, side);
    if on {
        c.fill_round_rect(knob, side / 2, ink, 245);
    } else {
        c.fill_round_rect(knob, side / 2, hex(0x0084_909b), 255);
    }
}

/// A panel inside a window that groups what belongs together.
pub(crate) fn card(c: &mut Canvas<'_>, p: &Palette, r: Rect, k: i32) {
    c.fill_round_rect(r, 12 * k, p.surface_raised, 120);
    outline(c, p, r, 12 * k, 28, k);
}

/// The part of a window under its title bar: darker (or lighter) than the glass around
/// it, so that text is easy to read whatever the wallpaper is.
pub(crate) fn well(c: &mut Canvas<'_>, p: &Palette, r: Rect, radius: i32) {
    for y in 0..r.h {
        // Only the lower corners are round.
        let row = y.max(r.h / 2);
        let cut = (0..radius)
            .take_while(|&x| round_cover(r.w, r.h, radius, x, row) < 128)
            .count() as i32;
        let line = Rect::new(r.x + cut, r.y + y, r.w - 2 * cut, 1);
        c.fill_round_rect(line, 0, p.background_bottom, 96);
    }
}

/// Steps the desktop back behind a panel that has the keyboard: what is under it stays
/// visible and clearly out of the way.
pub(crate) fn dim(c: &mut Canvas<'_>, p: &Palette, r: Rect) {
    c.fill_round_rect(r, 0, p.shadow, 96);
}

/// The glass a panel over the desktop is drawn on: tinted enough to read on whatever
/// is behind it.
pub(crate) fn overlay(c: &mut Canvas<'_>, p: &Palette, r: Rect, k: i32) {
    let round = 18 * k;
    shadow(c, p, r, round, (14 * k, 28 * k), 170);
    glass(c, p, r, round, k);
    c.fill_round_rect(r, round, p.surface_raised, 150);
    outline(c, p, r, round, 60, k);
}

/// Text straight on the wallpaper: light, with a soft shadow that keeps it readable over
/// bright places. (`x`, `y`) is where the baseline starts.
pub(crate) fn text_on_wallpaper(
    c: &mut Canvas<'_>,
    p: &Palette,
    text: &str,
    (x, y): (i32, i32),
    face: zelqa_gfx::Style,
    k: i32,
) {
    let (pad, up) = (12 * k, face.size as i32);
    let (w, h) = (text_w(text, face) + 2 * pad, up * 3 / 2 + 2 * pad);
    let mut px = vec![0u32; w as usize * h as usize];
    if let Some(mut mask) = Canvas::new(&mut px, w as u32, h as u32) {
        let white = Color::rgb(255, 255, 255);
        draw_text(&mut mask, text, pad, pad + up, face, white);
        let area = Rect::new(0, 0, w, h);
        let mut scratch = vec![0u32; zelqa_gfx::vector::blur_scratch_len(area)];
        mask.blur(area, 5 * k, &mut scratch);
    }
    for (row, line) in px.chunks_exact(w as usize).enumerate() {
        for (column, shade) in line.iter().enumerate() {
            // Just enough to lift the letters off a bright sky, never a visible dark cloud.
            let a = ((shade & 0xff) * 5 / 4).min(60) as u8;
            if a > 0 {
                let at = (x - pad + column as i32, y - pad - up + row as i32 + k);
                c.blend(at.0, at.1, p.shadow, a);
            }
        }
    }
    draw_text(c, text, x, y, face, p.text);
}
