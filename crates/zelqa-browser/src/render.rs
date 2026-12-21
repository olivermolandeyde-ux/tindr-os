// SPDX-License-Identifier: Apache-2.0
//! Integer painting of a browser layout on `zelqa-gfx`: panels, text, bullets,
//! PNG images and form controls. Colours come from the design palette and the
//! computed CSS style, so host renders and QEMU captures are pixel-identical.

use alloc::format;
use alloc::string::String;
use zelqa_design::{Color, Palette, type_scale as ts};
use zelqa_gfx::{Canvas, FP, Rect, Style as FontStyle, Typeface, system_fonts};

use crate::layout::{InputKind, Layout, Paint, PxRect};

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
/// and clipped to `clip`. `image` resolves an `<img src>` to PNG bytes.
#[allow(clippy::too_many_arguments)]
pub fn paint_at(
    c: &mut Canvas<'_>,
    layout: &Layout,
    palette: &Palette,
    page: Color,
    origin: (i32, i32),
    clip: PxRect,
    image: fn(&str) -> Option<&'static [u8]>,
) {
    let canvas = PxRect::new(0, 0, c.width(), c.height());
    let clip = intersect(clip, canvas).unwrap_or(PxRect::new(0, 0, 0, 0));
    if clip.w <= 0 || clip.h <= 0 {
        return;
    }
    c.fill_rect(Rect::new(clip.x, clip.y, clip.w, clip.h), page);
    let shift = |r: PxRect| PxRect::new(r.x + origin.0, r.y + origin.1, r.w, r.h);
    for item in &layout.paints {
        match item {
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
                let bw = (*border).max(0);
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
                color,
                underline,
                width,
            } => {
                let sx = *x + origin.0;
                let by = *baseline + origin.1;
                if sx < clip.x
                    || sx + *width > clip.x + clip.w
                    || by > clip.y + clip.h
                    || by - (*px as i32) < clip.y
                {
                    continue;
                }
                draw_str(c, text, sx, by, *px, *bold, *color);
                if *underline {
                    c.fill_rect(Rect::new(sx, by + 2, (*width).max(1), 1), *color);
                }
            }
            Paint::Bullet { x, y, color } => {
                let bx = *x + origin.0;
                let by = *y + origin.1;
                if bx >= clip.x
                    && bx + 6 <= clip.x + clip.w
                    && by >= clip.y
                    && by + 3 <= clip.y + clip.h
                {
                    c.fill_round_rect(Rect::new(bx, by - 3, 6, 6), 3, *color, 255);
                }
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
                paint_input(c, target, *kind, text, *checked, *focused, palette);
            }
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
    paint_at(c, layout, palette, page, (0, 0), clip, image);
}

fn paint_png(c: &mut Canvas<'_>, img: &zelqa_png::Image, target: PxRect, clipped: PxRect) {
    if target.w <= 0 || target.h <= 0 {
        return;
    }
    let (iw, ih) = (img.width().max(1), img.height().max(1));
    for y in clipped.y..clipped.y + clipped.h {
        let ty = (y - target.y) as u32;
        let sy = (ty * ih / target.h as u32).min(ih - 1);
        for x in clipped.x..clipped.x + clipped.w {
            let tx = (x - target.x) as u32;
            let sx = (tx * iw / target.w as u32).min(iw - 1);
            if let Some(px) = img.pixel(sx, sy) {
                c.blend(x, y, Color::rgb(px.r, px.g, px.b), px.a);
            }
        }
    }
}

fn paint_input(
    c: &mut Canvas<'_>,
    rect: PxRect,
    kind: InputKind,
    text: &str,
    checked: bool,
    focused: bool,
    palette: &Palette,
) {
    let r = Rect::new(rect.x, rect.y, rect.w, rect.h);
    match kind {
        InputKind::Text => {
            c.fill_rect(r, palette.surface_raised);
            outline(
                c,
                r,
                if focused {
                    palette.accent
                } else {
                    palette.line
                },
                1,
            );
            let x = r.x + 8;
            draw_str(c, text, x, r.y + 18, 15, false, palette.text);
            if focused {
                let cx = x + text_w(text, 15, false) + 1;
                c.fill_rect(Rect::new(cx, r.y + 5, 1, r.h - 10), palette.accent);
            }
        }
        InputKind::Checkbox => {
            c.fill_rect(r, palette.surface_raised);
            outline(
                c,
                r,
                if focused {
                    palette.accent
                } else {
                    palette.line
                },
                1,
            );
            if checked {
                c.fill_rect(
                    Rect::new(r.x + 4, r.y + 4, r.w - 8, r.h - 8),
                    palette.accent,
                );
            }
        }
        InputKind::Button | InputKind::Submit => {
            let bg = if kind == InputKind::Submit {
                palette.accent
            } else {
                palette.surface
            };
            let fg = if kind == InputKind::Submit {
                palette.on_accent
            } else {
                palette.text
            };
            c.fill_rect(r, bg);
            outline(
                c,
                r,
                if focused {
                    palette.accent_strong
                } else {
                    palette.line
                },
                1,
            );
            let tw = text_w(text, 15, true);
            draw_str(c, text, r.x + (r.w - tw) / 2, r.y + 19, 15, true, fg);
        }
    }
}

fn outline(c: &mut Canvas<'_>, r: Rect, color: Color, w: i32) {
    c.fill_rect(Rect::new(r.x, r.y, r.w, w), color);
    c.fill_rect(Rect::new(r.x, r.y + r.h - w, r.w, w), color);
    c.fill_rect(Rect::new(r.x, r.y, w, r.h), color);
    c.fill_rect(Rect::new(r.x + r.w - w, r.y, w, r.h), color);
}

/// A short deterministic digest of the layout (paint kinds and text), used by
/// UI scripts to compare pages between host and guest.
pub fn layout_digest(layout: &Layout) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    let mut mix = |v: u32| {
        hash ^= v;
        hash = hash.wrapping_mul(0x0100_0193);
    };
    mix(layout.paints.len() as u32);
    for item in &layout.paints {
        match item {
            Paint::Panel { rect, border, .. } => {
                mix(1);
                mix(rect.x as u32);
                mix(rect.y as u32);
                mix(rect.w as u32);
                mix(rect.h as u32);
                mix(*border as u32);
            }
            Paint::Text {
                x,
                baseline,
                text,
                width,
                ..
            } => {
                mix(2);
                mix(*x as u32);
                mix(*baseline as u32);
                mix(*width as u32);
                for b in text.bytes() {
                    mix(u32::from(b));
                }
            }
            Paint::Bullet { x, y, .. } => {
                mix(3);
                mix(*x as u32);
                mix(*y as u32);
            }
            Paint::Image { rect, src } => {
                mix(4);
                mix(rect.x as u32);
                mix(rect.w as u32);
                for b in src.bytes() {
                    mix(u32::from(b));
                }
            }
            Paint::Input {
                rect,
                kind,
                id,
                text,
                ..
            } => {
                mix(5);
                mix(*kind as u32);
                mix(rect.x as u32);
                mix(rect.y as u32);
                for b in id.bytes().chain(text.bytes()) {
                    mix(u32::from(b));
                }
            }
        }
    }
    hash
}

/// Painted-pixel digest used by UI scripts to compare renders.
pub fn paint_digest(layout: &Layout) -> String {
    let mut hash = 0x811c_9dc5u32;
    for item in &layout.paints {
        let text: String = match item {
            Paint::Text { text, .. } => text.clone(),
            Paint::Input { text, .. } => text.clone(),
            Paint::Image { src, .. } => src.clone(),
            _ => String::new(),
        };
        for b in text.bytes() {
            hash ^= u32::from(b);
            hash = hash.wrapping_mul(0x0100_0193);
        }
    }
    format!("{hash:08x}")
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
        assert_ne!(paint_digest(&layout), paint_digest(&layout3));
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
            (20, 30),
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
