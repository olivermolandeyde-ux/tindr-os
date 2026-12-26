// SPDX-License-Identifier: Apache-2.0
//! Integer painting of a browser layout on `zelqa-gfx`: panels, text, bullets,
//! PNG images and form controls. Colours come from the design palette and the
//! computed CSS style, so host renders and QEMU captures are pixel-identical.

use alloc::format;
use zelqa_design::{Color, Palette, type_scale as ts};
use zelqa_gfx::{Canvas, FP, Rect, Style as FontStyle, Typeface, system_fonts};

use crate::layout::{FormState, InputKind, Layout, Paint, PxRect};

fn font(px: u32, bold: bool) -> FontStyle {
    FontStyle {
        size: px,
        weight: if bold {
            ts::WEIGHT_BOLD
        } else {
            ts::WEIGHT_REGULAR
        },
        tracking: ts::TRACKING_BODY,
    }
}

fn draw_str(
    c: &mut Canvas<'_>,
    text: &str,
    x: i32,
    baseline: i32,
    px: u32,
    bold: bool,
    color: Color,
) {
    let style = font(px, bold);
    c.text(text, x * FP, baseline * FP, &style, color);
}

fn text_w(text: &str, px: u32, bold: bool) -> i32 {
    (system_fonts().measure(text, &font(px, bold)) / FP).max(0)
}

fn intersect(r: PxRect, clip: PxRect) -> Option<PxRect> {
    let x0 = r.x.max(clip.x);
    let y0 = r.y.max(clip.y);
    let x1 = (r.x + r.w).min(clip.x + clip.w);
    let y1 = (r.y + r.h).min(clip.y + clip.h);
    if x1 > x0 && y1 > y0 {
        Some(PxRect::new(x0, y0, x1 - x0, y1 - y0))
    } else {
        None
    }
}

/// Paints the layout onto `c` with the page palette, translated by `origin`
/// and clipped to `clip`, `scale` screen pixels to each CSS pixel. `image` resolves an
/// `<img src>` to PNG bytes. Returns where the caret belongs when a text field has focus.
#[allow(clippy::too_many_arguments)]
pub fn paint_at(
    c: &mut Canvas<'_>,
    layout: &Layout,
    palette: &Palette,
    page: Color,
    (origin, scale): ((i32, i32), i32),
    clip: PxRect,
    image: fn(&str) -> Option<&'static [u8]>,
) -> Option<Rect> {
    let canvas = PxRect::new(0, 0, c.width(), c.height());
    let clip = intersect(clip, canvas).unwrap_or(PxRect::new(0, 0, 0, 0));
    if clip.w <= 0 || clip.h <= 0 {
        return None;
    }
    c.fill_rect(Rect::new(clip.x, clip.y, clip.w, clip.h), page);
    let k = scale.max(1);
    let mut caret = None;
    let shift = |r: PxRect| PxRect::new(r.x * k + origin.0, r.y * k + origin.1, r.w * k, r.h * k);
    // What is drawn now: the whole window, or the part of it the page has cut out.
    let (window, mut clip) = (clip, clip);
    for item in &layout.paints {
        match item {
            Paint::Cut(cut) => {
                let cut = cut.map_or(Some(window), |cut| intersect(shift(cut), window));
                clip = cut.unwrap_or(PxRect::new(0, 0, 0, 0));
            }
            Paint::Box {
                rect,
                round,
                fill,
                down,
                border,
                lines,
            } => {
                let r = shift(*rect);
                let Some(seen) = intersect(r, clip) else {
                    continue;
                };
                let lines = (border.map(|b| b * k), lines);
                c.within(Rect::new(seen.x, seen.y, seen.w, seen.h), |c| {
                    paint_box(c, r, round * k, (fill, *down), lines);
                });
            }
            Paint::Shade {
                rect,
                round,
                blur,
                ink,
                of,
            } => {
                let (r, soft) = (shift(*rect), blur * k);
                let wide = PxRect::new(r.x - soft, r.y - soft, r.w + 2 * soft, r.h + 2 * soft);
                let Some(seen) = intersect(wide, clip) else {
                    continue;
                };
                let of = (shift(of.0), of.1 * k);
                shade_box(c, seen, (r, round * k, soft), *ink, of);
            }
            Paint::Panel {
                rect,
                color,
                border,
                border_color,
            } => {
                let Some(clipped) = intersect(shift(*rect), clip) else {
                    continue;
                };
                let r = Rect::new(clipped.x, clipped.y, clipped.w, clipped.h);
                if let Some(bg) = color {
                    c.fill_rect(r, *bg);
                }
                let bw = (*border).max(0) * k;
                let bc = border_color.unwrap_or(palette.line);
                if bw > 0 {
                    let full = shift(*rect);
                    c.fill_rect(
                        Rect::new(clipped.x, full.y, clipped.w, bw.min(clipped.h)),
                        bc,
                    );
                    let by = full.y + full.h - bw;
                    if by < clipped.y + clipped.h && by >= clipped.y {
                        c.fill_rect(Rect::new(clipped.x, by, clipped.w, bw), bc);
                    }
                    if full.x >= clipped.x {
                        c.fill_rect(
                            Rect::new(full.x, clipped.y, bw.min(clipped.w), clipped.h),
                            bc,
                        );
                    }
                    let bx = full.x + full.w - bw;
                    if bx >= clipped.x && bx < clipped.x + clipped.w {
                        c.fill_rect(Rect::new(bx, clipped.y, bw, clipped.h), bc);
                    }
                }
            }
            Paint::Text {
                x,
                baseline,
                text,
                px,
                bold,
                face,
                color,
                underline,
                width,
                tracking,
            } => {
                let sx = *x * k + origin.0;
                let by = *baseline * k + origin.1;
                let (px, width) = (*px * k as u32, *width * k);
                // What is partly inside is drawn and cut by the edge.
                if sx + width <= clip.x
                    || sx >= clip.x + clip.w
                    || by - (px as i32) >= clip.y + clip.h
                    || by + 3 * k <= clip.y
                {
                    continue;
                }
                let style = FontStyle {
                    tracking: *tracking,
                    ..font(px, *bold)
                };
                c.within(Rect::new(clip.x, clip.y, clip.w, clip.h), |c| {
                    c.text_with(&face.stack(), text, sx * FP, by * FP, &style, *color);
                    if *underline {
                        c.fill_rect(Rect::new(sx, by + 2 * k, width.max(1), k), *color);
                    }
                });
            }
            Paint::Bullet { x, y, color } => {
                let bx = *x * k + origin.0;
                let by = *y * k + origin.1;
                c.within(Rect::new(clip.x, clip.y, clip.w, clip.h), |c| {
                    c.fill_round_rect(Rect::new(bx, by - 3 * k, 6 * k, 6 * k), 3 * k, *color, 255);
                });
            }
            Paint::Image { rect, src } => {
                let target = shift(*rect);
                let Some(clipped) = intersect(target, clip) else {
                    continue;
                };
                match image(src).and_then(|bytes| zelqa_png::decode(bytes).ok()) {
                    Some(img) => paint_png(c, &img, target, clipped),
                    None => {
                        let r = Rect::new(clipped.x, clipped.y, clipped.w, clipped.h);
                        c.fill_rect(r, palette.surface);
                        c.fill_rect(Rect::new(target.x, target.y, target.w, 1), palette.line);
                        let label = format!("bilde mangler: {src}");
                        if clipped.y + 18 <= clip.y + clip.h && target.y + 18 >= clip.y {
                            draw_str(
                                c,
                                &label,
                                target.x + 8,
                                target.y + 18,
                                12,
                                false,
                                palette.text_muted,
                            );
                        }
                    }
                }
            }
            Paint::Input {
                rect,
                kind,
                text,
                checked,
                focused,
                caret: before,
                slide,
                colors,
                ..
            } => {
                let target = shift(*rect);
                if target.x < clip.x
                    || target.y < clip.y
                    || target.x + target.w > clip.x + clip.w
                    || target.y + target.h > clip.y + clip.h
                {
                    continue;
                }
                let at = paint_input(
                    c,
                    (target, k),
                    *kind,
                    (text, *before, *slide, *colors),
                    *checked,
                    *focused,
                    palette,
                );
                caret = caret.or(at);
            }
        }
    }
    caret
}

/// A box of a page: what fills it, and then its lines.
fn paint_box(
    c: &mut Canvas<'_>,
    r: PxRect,
    round: i32,
    (fill, down): (&[(Color, u8); 2], bool),
    (border, lines): ([i32; 4], &[(Color, u8); 4]),
) {
    let whole = Rect::new(r.x, r.y, r.w, r.h);
    let even = (0..4).all(|n| border[n] == border[0] && lines[n] == lines[0]);
    let lined = border[0] > 0 && lines[0].1 > 0;
    // A line all the way round follows the corners: a ring, by filling twice.
    let ring = even && lined && round > 0;
    if ring && fill[0] == fill[1] && fill[0].1 == 255 && lines[0].1 == 255 {
        let b = border[0];
        c.fill_round_rect(whole, round, lines[0].0, 255);
        let inner = Rect::new(r.x + b, r.y + b, r.w - 2 * b, r.h - 2 * b);
        c.fill_round_rect(inner, (round - b).max(0), fill[0].0, 255);
        return;
    }
    if fill[0] == fill[1] {
        if fill[0].1 > 0 {
            c.fill_round_rect(whole, round, fill[0].0, fill[0].1);
        }
    } else {
        blend_box(c, r, round, fill, down);
    }
    if ring {
        ring_box(c, r, round, border[0], lines[0]);
        return;
    }
    let [top, right, low, left] = border;
    let sides = [
        Rect::new(r.x, r.y, r.w, top),
        Rect::new(r.x + r.w - right, r.y + top, right, r.h - top - low),
        Rect::new(r.x, r.y + r.h - low, r.w, low),
        Rect::new(r.x, r.y + top, left, r.h - top - low),
    ];
    for (side, (ink, covers)) in sides.into_iter().zip(lines) {
        if side.w > 0 && side.h > 0 && *covers > 0 {
            c.fill_round_rect(side, 0, *ink, *covers);
        }
    }
}

/// The shadow `r` with an edge `soft` pixels to each side, where `seen` is, outside `of`.
fn shade_box(
    c: &mut Canvas<'_>,
    seen: PxRect,
    (r, round, soft): (PxRect, i32, i32),
    (ink, covers): (Color, u8),
    (of, of_round): (PxRect, i32),
) {
    if r.w <= 0 || r.h <= 0 {
        return;
    }
    // The corners of what is soft are rounder than those of the box.
    let round = round.max(soft / 2).clamp(0, r.w.min(r.h) / 2);
    let (x1, y1) = (seen.x + seen.w, seen.y + seen.h);
    for y in seen.y..y1 {
        let past = |x: i32| (of.x + of_round..of.x + of.w - of_round).contains(&x);
        let inside = y >= of.y && y < of.y + of.h;
        let mut x = seen.x;
        while x < x1 {
            // Straight past what the box itself covers.
            if inside && past(x) {
                x = (of.x + of.w - of_round).max(x + 1);
                continue;
            }
            let hole = 255 - covered(of, of_round, x, y);
            let there = if soft == 0 {
                covered(r, round, x, y)
            } else {
                softly(outside(r, round, x, y), soft)
            };
            let a = i32::from(covers) * there * hole / (255 * 255);
            if a > 0 {
                c.fill_round_rect(Rect::new(x, y, 1, 1), 0, ink, a as u8);
            }
            x += 1;
        }
    }
}

/// How far the middle of a pixel is outside a box with round corners, in 1/256 pixels.
fn outside(r: PxRect, round: i32, x: i32, y: i32) -> i32 {
    let off = |v: i32, from: i32, size: i32| {
        let v = 2 * v + 1;
        (2 * (from + round) - v).max(v - 2 * (from + size - round)) * 128
    };
    let (dx, dy) = (off(x, r.x, r.w), off(y, r.y, r.h));
    let far = if dx > 0 && dy > 0 {
        let (dx, dy) = (i64::from(dx), i64::from(dy));
        zelqa_gfx::isqrt(dx * dx + dy * dy) as i32
    } else {
        dx.max(dy)
    };
    far - round * 256
}

/// How dark a shadow is `far` outside its edge, of 255: from all to nothing, `soft`
/// pixels to each side, slowly at both ends.
fn softly(far: i32, soft: i32) -> i32 {
    let whole = i64::from(soft) * 512;
    let t = (i64::from(soft) * 256 - i64::from(far)).clamp(0, whole) * 1024 / whole;
    (((t * t * (3 * 1024 - 2 * t)) >> 20) * 255 / 1024) as i32
}

/// How much of the pixel at (`x`, `y`) of a box with round corners is in it, of 255.
fn covered(r: PxRect, round: i32, x: i32, y: i32) -> i32 {
    if r.w <= 0 || r.h <= 0 {
        return 0;
    }
    let round = round.clamp(0, r.w.min(r.h) / 2);
    // In halves of a pixel, from its middle to that of the nearest corner's circle.
    let off = |v: i32, from: i32, size: i32| {
        let (near, far) = (2 * (from + round), 2 * (from + size - round));
        let v = 2 * v + 1;
        (near - v).max(v - far)
    };
    let (dx, dy) = (off(x, r.x, r.w), off(y, r.y, r.h));
    if x < r.x || y < r.y || x >= r.x + r.w || y >= r.y + r.h {
        return 0;
    }
    if dx <= 0 || dy <= 0 {
        return 255;
    }
    let (dx, dy) = (i64::from(dx) * 128, i64::from(dy) * 128);
    let far = zelqa_gfx::isqrt(dx * dx + dy * dy) as i32 - round * 256;
    (128 - far).clamp(0, 255)
}

/// A line of `wide` pixels round a box, along its corners.
fn ring_box(c: &mut Canvas<'_>, r: PxRect, round: i32, wide: i32, (ink, covers): (Color, u8)) {
    let inner = PxRect::new(r.x + wide, r.y + wide, r.w - 2 * wide, r.h - 2 * wide);
    let band = round.max(wide) + 1;
    let (top, low) = (r.y.max(0), (r.y + r.h).min(c.height()));
    for y in top..low {
        let edge = y < r.y + band || y >= r.y + r.h - band;
        let mut x = r.x.max(0);
        while x < (r.x + r.w).min(c.width()) {
            if !edge && x >= r.x + band && x < r.x + r.w - band {
                x = r.x + r.w - band;
                continue;
            }
            let own = covered(r, round, x, y) - covered(inner, (round - wide).max(0), x, y);
            if own > 0 {
                c.blend(x, y, ink, (own * i32::from(covers) / 255) as u8);
            }
            x += 1;
        }
    }
}

/// One colour going over into another, down or across.
fn blend_box(c: &mut Canvas<'_>, r: PxRect, round: i32, fill: &[(Color, u8); 2], down: bool) {
    let [(a, from), (b, to)] = *fill;
    let whole = (if down { r.h } else { r.w } - 1).max(1);
    let mix = |a: u8, b: u8, at: i32| {
        (i32::from(a) + (i32::from(b) - i32::from(a)) * at / whole).clamp(0, 255) as u8
    };
    for y in r.y.max(0)..(r.y + r.h).min(c.height()) {
        for x in r.x.max(0)..(r.x + r.w).min(c.width()) {
            let at = if down { y - r.y } else { x - r.x };
            let ink = Color::rgb(mix(a.r, b.r, at), mix(a.g, b.g, at), mix(a.b, b.b, at));
            let own = covered(r, round, x, y) * i32::from(mix(from, to, at)) / 255;
            c.blend(x, y, ink, own as u8);
        }
    }
}

/// Convenience wrapper: paints at the origin, clipped to the canvas.
pub fn paint(
    c: &mut Canvas<'_>,
    layout: &Layout,
    palette: &Palette,
    page: Color,
    image: fn(&str) -> Option<&'static [u8]>,
) {
    let clip = PxRect::new(0, 0, c.width(), c.height());
    if let Some(caret) = paint_at(c, layout, palette, page, ((0, 0), 1), clip, image) {
        c.fill_rect(caret, palette.accent);
    }
}

fn paint_png(c: &mut Canvas<'_>, img: &zelqa_png::Image, target: PxRect, clipped: PxRect) {
    if target.w <= 0 || target.h <= 0 {
        return;
    }
    let (iw, ih) = (img.width().max(1), img.height().max(1));
    // The mean of the picture's pixels under each pixel of the screen: skipping some
    // would make a smaller picture grainy.
    let span = |at: i32, side: i32, source: u32| {
        let from = (at as u32 * source / side as u32).min(source - 1);
        let to = ((at as u32 + 1) * source / side as u32).clamp(from + 1, source);
        from..to
    };
    for y in clipped.y..clipped.y + clipped.h {
        for x in clipped.x..clipped.x + clipped.w {
            let (mut sum, mut alpha, mut n) = ([0u32; 3], 0u32, 0u32);
            for sy in span(y - target.y, target.h, ih) {
                for sx in span(x - target.x, target.w, iw) {
                    if let Some(px) = img.pixel(sx, sy) {
                        let a = u32::from(px.a);
                        for (s, v) in sum.iter_mut().zip([px.r, px.g, px.b]) {
                            *s += u32::from(v) * a;
                        }
                        alpha += a;
                    }
                    n += 1;
                }
            }
            if alpha > 0 {
                let [r, g, b] = sum.map(|s| (s / alpha) as u8);
                c.blend(x, y, Color::rgb(r, g, b), (alpha / n) as u8);
            }
        }
    }
}

/// How far the text in a field `room` wide is moved to the left: as far as it was `held`,
/// or as near to that as shows the caret.
fn slide_for(to_caret: i32, room: i32, held: i32, k: i32) -> i32 {
    held.clamp((to_caret + 3 * k - room).max(0), to_caret)
}

/// How far the text in field `id`, `width` CSS pixels wide, is moved to the left.
pub fn field_slide(form: &FormState, id: &str, width: i32) -> i32 {
    let to_caret = text_w(&form.value(id)[..form.caret(id)], 15, false);
    slide_for(to_caret, width - 16, form.held_slide(id), 1)
}

/// The byte of `text` that a click `x` from the left of a field is nearest to, when the text
/// is moved `slide` to the left. All in CSS pixels.
pub fn field_at(text: &str, slide: i32, x: i32) -> usize {
    let x = x - 8 + slide;
    let places = text.char_indices().map(|(at, _)| at).chain([text.len()]);
    places
        .min_by_key(|&at| (text_w(&text[..at], 15, false) - x).abs())
        .unwrap_or(text.len())
}

fn paint_input(
    c: &mut Canvas<'_>,
    (rect, k): (PxRect, i32),
    kind: InputKind,
    (text, before, held, colors): (&str, usize, i32, Option<(Color, Color)>),
    checked: bool,
    focused: bool,
    palette: &Palette,
) -> Option<Rect> {
    let r = Rect::new(rect.x, rect.y, rect.w, rect.h);
    let px = 15 * k as u32;
    let edge = if focused {
        palette.accent
    } else {
        palette.line
    };
    // A border drawn as a larger shape under a smaller one, so the corners are smooth.
    let field = |c: &mut Canvas<'_>, radius: i32, fill: Color| {
        c.fill_round_rect(r, radius * k, edge, 255);
        let inner = Rect::new(r.x + k, r.y + k, r.w - 2 * k, r.h - 2 * k);
        c.fill_round_rect(inner, (radius - 1) * k, fill, 255);
    };
    match kind {
        InputKind::Text => {
            field(c, 6, palette.surface_raised);
            // The text slides to the left as far as it takes to show the caret.
            let room = Rect::new(r.x + 8 * k, r.y + k, r.w - 16 * k, r.h - 2 * k);
            let to_caret = text_w(&text[..before], px, false);
            let slide = if focused {
                slide_for(to_caret, room.w, held * k, k)
            } else {
                0
            };
            let x = room.x - slide;
            c.within(room, |c| {
                draw_str(c, text, x, r.y + 18 * k, px, false, palette.text);
            });
            if focused {
                let at = x + to_caret + k;
                return Some(Rect::new(at, r.y + 5 * k, 2 * k, r.h - 10 * k));
            }
        }
        InputKind::Checkbox => {
            field(c, 4, palette.surface_raised);
            if checked {
                let mark = Rect::new(r.x + 4 * k, r.y + 4 * k, r.w - 8 * k, r.h - 8 * k);
                c.fill_round_rect(mark, 2 * k, palette.accent, 255);
            }
        }
        InputKind::Button | InputKind::Submit => {
            let (bg, fg) = match (colors, kind) {
                (Some(own), _) => own,
                (None, InputKind::Submit) => (palette.accent, palette.on_accent),
                _ => (palette.surface, palette.text),
            };
            field(c, 7, bg);
            let tw = text_w(text, px, true);
            draw_str(c, text, r.x + (r.w - tw) / 2, r.y + 19 * k, px, true, fg);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::Stylesheet;
    use crate::html;
    use crate::layout::{FormState, layout_document};
    use crate::pages;
    use alloc::vec;
    use alloc::vec::Vec;

    fn frame(page: &pages::Page, w: u32, h: u32) -> (Vec<u32>, Layout) {
        let doc = html::parse(page.html).unwrap();
        let sheet = Stylesheet::parse(page.css).unwrap();
        let palette = zelqa_design::Appearance::Light.palette();
        let layout = layout_document(&doc, &sheet, palette, w as i32 - 24, &FormState::new());
        let mut px = vec![0u32; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w, h).unwrap();
        paint(
            &mut c,
            &layout,
            palette,
            palette.surface_raised,
            pages::image,
        );
        (px, layout)
    }

    #[test]
    fn paints_pages_with_text_images_and_controls() {
        let home = pages::page("hjem").unwrap();
        let (px, layout) = frame(home, 640, 520);
        assert!(
            layout
                .paints
                .iter()
                .any(|p| matches!(p, Paint::Image { .. }))
        );
        assert!(
            layout
                .paints
                .iter()
                .any(|p| matches!(p, Paint::Text { .. }))
        );
        let background = zelqa_gfx::rgb(zelqa_design::Appearance::Light.palette().surface_raised);
        assert!(px.iter().any(|&p| p != background));
        let (px2, _) = frame(home, 640, 520);
        assert_eq!(px, px2);
        let form = pages::page("skjema").unwrap();
        let (px3, layout3) = frame(form, 640, 520);
        assert_ne!(px, px3);
        assert_ne!(layout.paints.len(), layout3.paints.len());
    }

    #[test]
    fn missing_image_draws_a_placeholder_not_a_panic() {
        let doc = html::parse("<body><img src=\"missing.png\" width=\"80\" height=\"40\"></body>")
            .unwrap();
        let sheet = Stylesheet::parse("").unwrap();
        let palette = zelqa_design::Appearance::Light.palette();
        let layout = layout_document(&doc, &sheet, palette, 200, &FormState::new());
        let mut px = vec![0u32; 120 * 80];
        let mut c = Canvas::new(&mut px, 120, 80).unwrap();
        paint(
            &mut c,
            &layout,
            palette,
            palette.surface_raised,
            pages::image,
        );
        assert!(px.iter().any(|&p| p == zelqa_gfx::rgb(palette.line)));
    }

    #[test]
    fn paint_at_translates_and_clips_to_the_window() {
        let home = pages::page("hjem").unwrap();
        let doc = html::parse(home.html).unwrap();
        let sheet = Stylesheet::parse(home.css).unwrap();
        let palette = zelqa_design::Appearance::Light.palette();
        let layout = layout_document(&doc, &sheet, palette, 240, &FormState::new());
        let mut px = vec![0u32; 300 * 220];
        let bg = zelqa_gfx::rgb(palette.background);
        px.fill(bg);
        let mut c = Canvas::new(&mut px, 300, 220).unwrap();
        let clip = PxRect::new(20, 30, 200, 120);
        paint_at(
            &mut c,
            &layout,
            palette,
            palette.surface_raised,
            ((20, 30), 1),
            clip,
            pages::image,
        );
        // Pixels outside the clip keep the background.
        assert_eq!(px[0], bg);
        assert_eq!(px[219 * 300 + 299], bg);
        // Inside the clip some page pixel differs.
        assert!(px.iter().skip(30 * 300 + 20).take(120).any(|&p| p != bg));
    }
}
