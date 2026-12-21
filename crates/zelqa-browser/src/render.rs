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

/// Paints the layout onto `c` with the page palette. `image` resolves an
/// `<img src>` to PNG bytes, or `None` when the image is missing (drawn as a
/// placeholder frame with the alt text omitted).
pub fn paint(
    c: &mut Canvas<'_>,
    layout: &Layout,
    palette: &Palette,
    page: Color,
    image: fn(&str) -> Option<&'static [u8]>,
) {
    c.fill_rect(Rect::new(0, 0, c.width(), c.height()), page);
    for item in &layout.paints {
        match item {
            Paint::Panel {
                rect,
                color,
                border,
                border_color,
            } => {
                let r = Rect::new(rect.x, rect.y, rect.w, rect.h);
                if let Some(bg) = color {
                    c.fill_rect(r, *bg);
                }
                let bw = (*border).max(0);
                let bc = border_color.unwrap_or(palette.line);
                if bw > 0 {
                    c.fill_rect(Rect::new(r.x, r.y, r.w, bw), bc);
                    c.fill_rect(Rect::new(r.x, r.y + r.h - bw, r.w, bw), bc);
                    c.fill_rect(Rect::new(r.x, r.y, bw, r.h), bc);
                    c.fill_rect(Rect::new(r.x + r.w - bw, r.y, bw, r.h), bc);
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
                draw_str(c, text, *x, *baseline, *px, *bold, *color);
                if *underline {
                    let uy = *baseline + 2;
                    c.fill_rect(Rect::new(*x, uy, (*width).max(1), 1), *color);
                }
            }
            Paint::Bullet { x, y, color } => {
                c.fill_round_rect(Rect::new(*x, *y - 3, 6, 6), 3, *color, 255);
            }
            Paint::Image { rect, src } => {
                let target = Rect::new(rect.x, rect.y, rect.w, rect.h);
                match image(src).and_then(|bytes| zelqa_png::decode(bytes).ok()) {
                    Some(img) => paint_png(c, &img, target),
                    None => {
                        c.fill_rect(target, palette.surface);
                        c.fill_rect(Rect::new(target.x, target.y, target.w, 1), palette.line);
                        c.fill_rect(
                            Rect::new(target.x, target.y + target.h - 1, target.w, 1),
                            palette.line,
                        );
                        let label = format!("bilde mangler: {src}");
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
            Paint::Input {
                rect,
                kind,
                text,
                checked,
                focused,
                ..
            } => paint_input(c, *rect, *kind, text, *checked, *focused, palette),
        }
    }
}

fn paint_png(c: &mut Canvas<'_>, img: &zelqa_png::Image, target: Rect) {
    if target.w <= 0 || target.h <= 0 {
        return;
    }
    let (iw, ih) = (img.width().max(1), img.height().max(1));
    for ty in 0..target.h {
        let sy = (ty as u32 * ih / target.h as u32).min(ih - 1);
        for tx in 0..target.w {
            let sx = (tx as u32 * iw / target.w as u32).min(iw - 1);
            if let Some(px) = img.pixel(sx, sy) {
                c.blend(
                    target.x + tx,
                    target.y + ty,
                    Color::rgb(px.r, px.g, px.b),
                    px.a,
                );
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
            let label = if text.is_empty() { "" } else { text };
            let x = r.x + 8;
            draw_str(c, label, x, r.y + 18, 15, false, palette.text);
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

/// Paints a placeholder page with the given message (used for error pages).
pub fn paint_message(c: &mut Canvas<'_>, palette: &Palette, page: Color, title: &str, body: &str) {
    c.fill_rect(Rect::new(0, 0, c.width(), c.height()), page);
    draw_str(c, title, 20, 48, 26, true, palette.text);
    draw_str(c, body, 20, 82, 15, false, palette.text_muted);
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
        // Two renders of the same page are bit-identical.
        let (px2, _) = frame(home, 640, 520);
        assert_eq!(px, px2);
        // A different page gives a different render and digest.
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
}
