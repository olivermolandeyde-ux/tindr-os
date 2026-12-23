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
                let style = font(px, *bold);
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
